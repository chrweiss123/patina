// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads the output of one check into an item: the rules `count`, `value`, `each` and `info`
//! (see `format::Rule`).
//!
//! The output comes from a device and is not trusted: only its first [`MAX_OUTPUT_BYTES`] and
//! [`MAX_LINES`] lines are read, each line is cut to [`MAX_LINE_BYTES`], the work is bounded by
//! a CPU time budget, every text taken from it is cleaned to one line and cut, and numbers are
//! checked. Nothing here panics on any output.

use std::collections::BTreeMap;

use crate::cleantext::{cut_bytes, one_line_max};
use crate::i18n::{count_text, decimal, fill, tr};

use super::format::{Check, Rule};
use super::matcher::{compile, Budget, Found, Pattern, OUTPUT_BUDGET};
use super::{shown, CommandOutput, Item, Status};

/// Most bytes of an output that are read.
pub const MAX_OUTPUT_BYTES: usize = 1 << 20;
/// Most lines of an output that are read.
pub const MAX_LINES: usize = 20_000;
/// Longest line that is searched, in bytes (a longer one is cut).
pub const MAX_LINE_BYTES: usize = 2048;
/// Longest name shown, in characters.
const MAX_NAME_CHARS: usize = 40;
/// Longest value text shown, in characters.
const MAX_VALUE_CHARS: usize = 80;
/// Longest detail, in characters.
pub const MAX_DETAIL_CHARS: usize = 240;
/// Most names listed in a detail.
const MAX_LISTED: usize = 5;
/// Most distinct names the rule `each` keeps.
const MAX_NAMES: usize = 4096;
/// Longest text that is read as a number, in bytes.
const MAX_NUMBER_BYTES: usize = 32;

/// The lines of `text` that are read: cut as above, without `\r`.
pub fn lines(text: &str) -> Vec<&str> {
    cut_bytes(text, MAX_OUTPUT_BYTES)
        .lines()
        .take(MAX_LINES)
        .map(|line| cut_bytes(line.strip_suffix('\r').unwrap_or(line), MAX_LINE_BYTES))
        .collect()
}

/// Whether [`lines`] leaves part of `text` out.
fn cut(text: &str) -> bool {
    text.len() > MAX_OUTPUT_BYTES
        || cut_bytes(text, MAX_OUTPUT_BYTES)
            .lines()
            .nth(MAX_LINES)
            .is_some()
}

/// `item` when only part of the output was read: what was not read may hold a problem, so
/// "all good" becomes unknown, and the detail says so.
fn partial(mut item: Item) -> Item {
    if item.status == Status::Ok {
        item.status = Status::Unknown;
    }
    item.detail = one_line_max(
        &format!(
            "{} {}",
            item.detail,
            tr("(only the first part of the output was read)")
        ),
        MAX_DETAIL_CHARS,
    );
    item
}

fn item(check: &Check, status: Status, detail: String) -> Item {
    Item {
        key: check.key.clone(),
        label: shown(&check.label),
        status,
        detail: one_line_max(&detail, MAX_DETAIL_CHARS),
    }
}

fn unknown(check: &Check, why: &'static str) -> Item {
    item(check, Status::Unknown, tr(why).to_owned())
}

/// The output could not be read within the budget.
struct TooSlow;

/// The item of `check` for its command's `output`.
pub fn evaluate(check: &Check, output: &CommandOutput) -> Item {
    if output.timed_out {
        return unknown(check, "The command did not finish in time.");
    }
    if let Some(code) = output.exit {
        if !check.exit.contains(&code) {
            return item(
                check,
                Status::Unknown,
                fill(
                    tr("The command failed (exit code {code})."),
                    &[("code", &code.to_string())],
                ),
            );
        }
    }
    // Patterns were compiled once when the profile was loaded; a failure here cannot happen
    // but is no reason to panic.
    let Ok(pattern) = compile(&check.pattern) else {
        return unknown(check, "The check's pattern cannot be used.");
    };
    let optional = |source: &Option<String>| source.as_deref().map(compile).transpose();
    let (Ok(expect), Ok(block), Ok(per), Ok(warn_match), Ok(bad_match)) = (
        optional(&check.expect),
        optional(&check.block),
        optional(&check.per),
        optional(&check.warn_match),
        optional(&check.bad_match),
    ) else {
        return unknown(check, "The check's pattern cannot be used.");
    };
    let lines = lines(&output.stdout);
    let budget = Budget::new(OUTPUT_BUDGET);
    if lines.iter().all(|line| line.trim().is_empty())
        && (check.rule != Rule::Count || expect.is_some())
    {
        return unknown(check, "The command gave no output.");
    }
    // Without an exit code (many network devices) and without a line that must be there, an
    // error message would count as "nothing found".
    if check.rule == Rule::Count && expect.is_none() && output.exit.is_none() {
        return unknown(
            check,
            "Without an exit code this check needs an expected line (expect).",
        );
    }
    if let Some(expect) = &expect {
        match find_line(&lines, &budget, |line| expect.is_match(line).then_some(())) {
            Ok(Some(())) => {}
            Ok(None) => return unknown(check, "The output was not understood."),
            Err(TooSlow) => return unknown(check, "The output took too long to read."),
        }
    }
    let whole = |item: Item| (item, false);
    let result = match check.rule {
        Rule::Count => count(check, &pattern, &lines, &budget).map(whole),
        Rule::Value => value(check, &pattern, per.as_ref(), &lines, &budget).map(whole),
        Rule::Each => each(check, &pattern, block.as_ref(), &lines, &budget),
        Rule::Info => info(
            check,
            &pattern,
            warn_match.as_ref(),
            bad_match.as_ref(),
            &lines,
            &budget,
        )
        .map(whole),
    };
    match result {
        Ok((item, dropped))
            if dropped
                || (matches!(check.rule, Rule::Count | Rule::Each) && cut(&output.stdout)) =>
        {
            partial(item)
        }
        Ok((item, _)) => item,
        Err(TooSlow) => unknown(check, "The output took too long to read."),
    }
}

/// The first line for which `found` gives something.
fn find_line<'a, T>(
    lines: &[&'a str],
    budget: &Budget,
    mut found: impl FnMut(&'a str) -> Option<T>,
) -> Result<Option<T>, TooSlow> {
    for line in lines {
        if budget.spent() {
            return Err(TooSlow);
        }
        if let Some(value) = found(line) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// The status of `value` against the thresholds of `check`.
fn grade(check: &Check, value: f64) -> Status {
    let reached = |threshold: Option<f64>| {
        threshold.is_some_and(|t| if check.lower { value <= t } else { value >= t })
    };
    if reached(check.bad) {
        Status::Bad
    } else if reached(check.warn) {
        Status::Warn
    } else {
        Status::Ok
    }
}

/// A number from a captured text: digits with an optional sign, decimal point and thousands
/// separators (`1,234`); `None` for anything else or a value that is not finite.
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_NUMBER_BYTES {
        return None;
    }
    let plain: String = text.chars().filter(|c| !matches!(c, ',' | '_')).collect();
    if !plain
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
    {
        return None;
    }
    plain.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The sum of the groups `value`, `value2` … `value9` of a match (`None` if `value` is no
/// number).
fn match_value(found: &Found<'_>) -> Option<f64> {
    let mut total = parse_number(found.group("value")?)?;
    for index in 2..=9 {
        if let Some(text) = found.group(&format!("value{index}")) {
            total += parse_number(text)?;
        }
    }
    total.is_finite().then_some(total)
}

/// A number as text: two decimals at most, none from 100 on, in the user's language.
pub fn number_text(value: f64) -> String {
    let text = if value.abs() >= 100.0 {
        format!("{value:.0}")
    } else {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    decimal(if text == "-0" { "0".to_owned() } else { text })
}

/// The detail of a value with the check's template (`{value}`, `{name}`).
fn value_detail(check: &Check, default: &'static str, name: &str, value: &str) -> String {
    let template = check
        .detail
        .as_deref()
        .map_or_else(|| tr(default).to_owned(), shown);
    fill(
        &template,
        &[
            ("name", &one_line_max(name, MAX_NAME_CHARS)),
            ("value", &one_line_max(value, MAX_VALUE_CHARS)),
        ],
    )
}

/// A list of names, at most [`MAX_LISTED`], with "+N more".
fn listed(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(MAX_LISTED)
        .map(|name| one_line_max(name, MAX_NAME_CHARS))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX_LISTED {
        text.push(' ');
        text.push_str(&fill(
            tr("+{count} more"),
            &[("count", &(names.len() - MAX_LISTED).to_string())],
        ));
    }
    text
}

fn count(
    check: &Check,
    pattern: &Pattern,
    lines: &[&str],
    budget: &Budget,
) -> Result<Item, TooSlow> {
    let mut names = Vec::new();
    for line in lines {
        if budget.spent() {
            return Err(TooSlow);
        }
        if let Some(found) = pattern.find(line) {
            let name = found
                .group("name")
                .or_else(|| found.index(0))
                .unwrap_or_default();
            names.push(one_line_max(name, MAX_NAME_CHARS));
        }
    }
    let status = grade(check, names.len() as f64);
    let detail = if names.is_empty() {
        tr("None found.").to_owned()
    } else {
        fill(
            &count_text(names.len(), "1 found: {list}", "{count} found: {list}"),
            &[("list", &listed(&names))],
        )
    };
    Ok(item(check, status, detail))
}

fn value(
    check: &Check,
    pattern: &Pattern,
    per: Option<&Pattern>,
    lines: &[&str],
    budget: &Budget,
) -> Result<Item, TooSlow> {
    let Some(mut number) = find_line(lines, budget, |line| {
        pattern.find(line).as_ref().and_then(match_value)
    })?
    else {
        return Ok(unknown(check, "The value was not found in the output."));
    };
    if let Some(per) = per {
        let mut count = 0usize;
        for line in lines {
            if budget.spent() {
                return Err(TooSlow);
            }
            count += usize::from(per.is_match(line));
        }
        if count == 0 {
            return Ok(unknown(check, "The value was not found in the output."));
        }
        number /= count as f64;
    }
    if let Some(scale) = check.scale {
        number /= scale;
    }
    let text = number_text(number);
    Ok(item(
        check,
        grade(check, number),
        value_detail(check, "{value}", "", &text),
    ))
}

fn each(
    check: &Check,
    pattern: &Pattern,
    block: Option<&Pattern>,
    lines: &[&str],
    budget: &Budget,
) -> Result<(Item, bool), TooSlow> {
    let mut dropped = false;
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in lines {
        if budget.spent() {
            return Err(TooSlow);
        }
        if let Some(found) = block.and_then(|block| block.find(line)) {
            current = one_line_max(found.group("name").unwrap_or_default(), MAX_NAME_CHARS);
        }
        for found in pattern.find_all(line) {
            let Some(value) = match_value(&found) else {
                continue;
            };
            let name = match found.group("name") {
                Some(name) => one_line_max(name, MAX_NAME_CHARS),
                None => current.clone(),
            };
            if let Some(total) = totals.get_mut(&name) {
                *total += value;
            } else if totals.len() < MAX_NAMES {
                totals.insert(name.clone(), value);
                order.push(name);
            } else {
                dropped = true;
            }
        }
    }
    if totals.is_empty() {
        return Ok((
            unknown(check, "The values were not found in the output."),
            false,
        ));
    }
    let scale = check.scale.unwrap_or(1.0);
    let graded: Vec<(&String, f64, Status)> = order
        .iter()
        .map(|name| {
            let value = totals[name] / scale;
            (name, value, grade(check, value))
        })
        .collect();
    let status = graded
        .iter()
        .map(|(_, _, status)| *status)
        .max_by_key(|status| status.rank())
        .unwrap_or(Status::Ok);
    let mut problems: Vec<&(&String, f64, Status)> = graded
        .iter()
        .filter(|(_, _, status)| *status != Status::Ok)
        .collect();
    // The worst first: by status, then by how far the value is.
    problems.sort_by(|a, b| {
        b.2.rank().cmp(&a.2.rank()).then_with(|| {
            let (x, y) = if check.lower { (a.1, b.1) } else { (b.1, a.1) };
            x.total_cmp(&y)
        })
    });
    let detail = if problems.is_empty() {
        let worst = graded
            .iter()
            .max_by(|a, b| {
                if check.lower {
                    b.1.total_cmp(&a.1)
                } else {
                    a.1.total_cmp(&b.1)
                }
            })
            .expect("not empty");
        fill(
            &count_text(
                graded.len(),
                "1 checked: {worst}",
                "{count} checked, the highest: {worst}",
            ),
            &[(
                "worst",
                &value_detail(check, "{name}: {value}", worst.0, &number_text(worst.1)),
            )],
        )
    } else {
        let names: Vec<String> = problems
            .iter()
            .map(|(name, value, _)| {
                value_detail(check, "{name}: {value}", name, &number_text(*value))
            })
            .collect();
        listed(&names)
    };
    Ok((item(check, status, detail), dropped))
}

fn info(
    check: &Check,
    pattern: &Pattern,
    warn_match: Option<&Pattern>,
    bad_match: Option<&Pattern>,
    lines: &[&str],
    budget: &Budget,
) -> Result<Item, TooSlow> {
    let found = find_line(lines, budget, |line| {
        pattern.find(line).map(|found| {
            found
                .group("value")
                .or_else(|| {
                    (pattern.group_count() > 0)
                        .then(|| found.index(1))
                        .flatten()
                })
                .or_else(|| found.index(0))
                .unwrap_or_default()
                .to_owned()
        })
    })?;
    let Some(text) = found else {
        return Ok(unknown(check, "The value was not found in the output."));
    };
    let text = one_line_max(&text, MAX_VALUE_CHARS);
    let status = if bad_match.is_some_and(|p| p.is_match(&text)) {
        Status::Bad
    } else if warn_match.is_some_and(|p| p.is_match(&text)) {
        Status::Warn
    } else {
        Status::Ok
    };
    Ok(item(
        check,
        status,
        value_detail(check, "{value}", "", &text),
    ))
}
