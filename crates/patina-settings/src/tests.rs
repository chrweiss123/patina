// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use patina_ids::{ModuleId, MsgRef, ViewId};
use patina_when::{Context, Value as CtxValue};
use std::time::{Duration, Instant};

fn int(min: i64, max: i64) -> Kind {
    Kind::Int { min, max, step: 1 }
}
fn text() -> Kind {
    Kind::Text {
        secret: false,
        multiline: false,
    }
}

fn schema() -> Schema {
    Schema::builder()
        .section(
            Section::new("terminal", "terminal", "terminal-title", 10)
                .item(
                    Item::new(
                        "terminal.font_size",
                        "font-size",
                        int(6, 72),
                        Value::Int(14),
                    )
                    .help("font-size-help")
                    .restart(),
                )
                .item(Item::new(
                    "terminal.scale",
                    "scale",
                    Kind::Float {
                        min: 0.5,
                        max: 4.0,
                        step: 0.1,
                    },
                    Value::Float(1.0),
                ))
                .item(Item::new(
                    "terminal.bell",
                    "bell",
                    Kind::Bool,
                    Value::Bool(true),
                ))
                .item(Item::new(
                    "terminal.shell",
                    "shell",
                    text(),
                    Value::Text(String::new()),
                ))
                .item(
                    Item::new(
                        "terminal.cursor",
                        "cursor",
                        Kind::Choice(vec![
                            Choice::new("block", "cursor-block"),
                            Choice::new("bar", "cursor-bar"),
                        ]),
                        Value::Text("block".into()),
                    )
                    .lock("settings.lock.terminal"),
                ),
        )
        .section(
            Section::new("ai", "ai", "ai-title", 5)
                .item(Item::new(
                    "ai.key",
                    "ai-key",
                    Kind::Text {
                        secret: true,
                        multiline: false,
                    },
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "ai.hosts",
                    "ai-hosts",
                    Kind::List(Box::new(text())),
                    Value::List(vec![]),
                ))
                .item(Item::new(
                    "ai.color",
                    "ai-color",
                    Kind::Color,
                    Value::Text("accent".into()),
                ))
                .item(Item::new(
                    "ai.chord",
                    "ai-chord",
                    Kind::Chord,
                    Value::Text("ctrl+shift+a".into()),
                ))
                .item(Item::new(
                    "ai.dir",
                    "ai-dir",
                    Kind::Path,
                    Value::Text(String::new()),
                ))
                .item(Item::new(
                    "ai.table",
                    "ai-table",
                    Kind::Custom(ViewId("ai.table".into())),
                    Value::List(vec![]),
                )),
        )
        .build()
        .expect("valid schema")
}

// -- schema -------------------------------------------------------------------------------

#[test]
fn sections_sort_by_order_then_id() {
    let s = schema();
    let ids: Vec<_> = s.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["ai", "terminal"]);
    let mut s = Schema::default();
    for id in ["b", "a", "c"] {
        s.add_section(Section::new(id, "m", "t", 1)).unwrap();
    }
    let ids: Vec<_> = s.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
}

fn errors(sections: Vec<Section>) -> Vec<SchemaError> {
    let mut b = Schema::builder();
    for s in sections {
        b = b.section(s);
    }
    b.build().expect_err("must be refused")
}

#[test]
fn duplicate_keys_and_sections_are_refused() {
    let item = || Item::new("a.b", "t", Kind::Bool, Value::Bool(false));
    let e = errors(vec![Section::new("s", "m", "t", 0)
        .item(item())
        .item(item())]);
    assert_eq!(e, [SchemaError::DuplicateKey("a.b".into())]);
    let e = errors(vec![
        Section::new("s", "m", "t", 0).item(item()),
        Section::new("t", "n", "t", 0).item(item()),
    ]);
    assert_eq!(e, [SchemaError::DuplicateKey("a.b".into())]);
    let e = errors(vec![
        Section::new("s", "m", "t", 0),
        Section::new("s", "n", "t", 0),
    ]);
    assert_eq!(e, [SchemaError::DuplicateSection("s".into())]);
}

#[test]
fn a_key_must_not_be_the_start_of_another() {
    let a = Item::new("a.b", "t", Kind::Bool, Value::Bool(false));
    let b = Item::new("a.b.c", "t", Kind::Bool, Value::Bool(false));
    let c = Item::new("a.bc", "t", Kind::Bool, Value::Bool(false));
    for (first, second) in [(&a, &b), (&b, &a)] {
        let e = errors(vec![Section::new("s", "m", "t", 0)
            .item(first.clone())
            .item(second.clone())]);
        assert!(matches!(e[0], SchemaError::KeyIsPrefix { .. }), "{e:?}");
    }
    Schema::builder()
        .section(Section::new("s", "m", "t", 0).item(a).item(c))
        .build()
        .expect("a.b and a.bc are fine");
}

#[test]
fn defaults_must_pass_their_kind() {
    let bad = |kind, default| {
        errors(vec![
            Section::new("s", "m", "t", 0).item(Item::new("x.y", "t", kind, default))
        ])
    };
    assert!(matches!(
        bad(int(1, 10), Value::Int(11))[0],
        SchemaError::BadDefault { .. }
    ));
    assert!(matches!(
        bad(Kind::Bool, Value::Int(1))[0],
        SchemaError::BadDefault { .. }
    ));
    assert!(matches!(
        bad(
            Kind::Choice(vec![Choice::new("a", "a")]),
            Value::Text("b".into())
        )[0],
        SchemaError::BadDefault { .. }
    ));
    assert!(matches!(
        bad(int(5, 1), Value::Int(3))[0],
        SchemaError::BadKind(_)
    ));
    assert!(matches!(
        bad(
            Kind::Int {
                min: 1,
                max: 5,
                step: 0
            },
            Value::Int(3)
        )[0],
        SchemaError::BadKind(_)
    ));
    assert!(matches!(
        bad(Kind::Choice(vec![]), Value::Text("a".into()))[0],
        SchemaError::BadKind(_)
    ));
    let twice = Kind::Choice(vec![Choice::new("a", "a"), Choice::new("a", "b")]);
    assert!(matches!(
        bad(twice, Value::Text("a".into()))[0],
        SchemaError::BadKind(_)
    ));
    let nan = Kind::Float {
        min: f64::NAN,
        max: 1.0,
        step: 0.1,
    };
    assert!(matches!(
        bad(nan, Value::Float(0.5))[0],
        SchemaError::BadKind(_)
    ));
    let deep = (0..6).fold(Kind::Bool, |k, _| Kind::List(Box::new(k)));
    assert!(matches!(
        bad(deep, Value::List(vec![]))[0],
        SchemaError::BadKind(_)
    ));
    assert!(matches!(
        errors(vec![Section::new("s", "m", "t", 0).item(Item::new(
            "X",
            "t",
            Kind::Bool,
            Value::Bool(false)
        ))])[0],
        SchemaError::BadId(_)
    ));
}

#[test]
fn defaults_are_stored_normalized() {
    let s = Schema::builder()
        .section(
            Section::new("s", "m", "t", 0)
                .item(Item::new(
                    "a.f",
                    "t",
                    Kind::Float {
                        min: 0.0,
                        max: 10.0,
                        step: 1.0,
                    },
                    Value::Int(3),
                ))
                .item(Item::new(
                    "a.c",
                    "t",
                    Kind::Color,
                    Value::Text("#FFAA00".into()),
                )),
        )
        .build()
        .unwrap();
    assert_eq!(s.item("a.f").unwrap().default, Value::Float(3.0));
    assert_eq!(
        s.item("a.c").unwrap().default,
        Value::Text("#ffaa00".into())
    );
}

#[test]
fn a_refused_section_changes_nothing_and_owners_can_leave() {
    let mut s = schema();
    let before = s.clone();
    let dup = Section::new("x", "m", "t", 0).item(Item::new(
        "terminal.bell",
        "t",
        Kind::Bool,
        Value::Bool(false),
    ));
    assert!(s.add_section(dup).is_err());
    assert_eq!(s, before);
    s.remove_owner(&ModuleId("ai".into()));
    assert!(s.item("ai.key").is_none());
    assert!(s.item("terminal.bell").is_some());
    assert_eq!(s.section_of("terminal.bell").unwrap().id, "terminal");
}

#[test]
fn when_decides_visibility() {
    let item = Item::new("a.b", "t", Kind::Bool, Value::Bool(false));
    let mut ctx = Context::default();
    ctx.set("module.ai.enabled", CtxValue::Bool(false));
    assert!(item.visible(&ctx));
}

// -- values by kind -------------------------------------------------------------------------

fn check(kind: Kind, v: Value) -> Result<Value, Invalid> {
    kind.validate(&v)
}

#[test]
fn numbers_respect_their_bounds() {
    assert!(check(int(1, 5), Value::Int(5)).is_ok());
    assert!(matches!(
        check(int(1, 5), Value::Int(6)),
        Err(Invalid::OutOfRange { .. })
    ));
    assert!(matches!(
        check(int(1, 5), Value::Float(2.0)),
        Err(Invalid::WrongType { .. })
    ));
    let f = Kind::Float {
        min: 0.0,
        max: 1.0,
        step: 0.1,
    };
    assert_eq!(check(f.clone(), Value::Int(1)), Ok(Value::Float(1.0)));
    assert!(matches!(
        check(f.clone(), Value::Float(1.5)),
        Err(Invalid::OutOfRange { .. })
    ));
    assert_eq!(
        check(f.clone(), Value::Float(f64::NAN)),
        Err(Invalid::NotFinite)
    );
    assert_eq!(
        check(f, Value::Float(f64::INFINITY)),
        Err(Invalid::NotFinite)
    );
}

#[test]
fn text_choice_and_list() {
    assert!(check(text(), Value::Text("a\nb".into())).is_err());
    let multi = Kind::Text {
        secret: false,
        multiline: true,
    };
    assert!(check(multi.clone(), Value::Text("a\nb\tc".into())).is_ok());
    assert!(check(multi, Value::Text("a\u{1b}b".into())).is_err());
    assert_eq!(
        check(text(), Value::Text("x".repeat(MAX_TEXT + 1))),
        Err(Invalid::TooLong)
    );
    let list = Kind::List(Box::new(int(0, 9)));
    assert!(check(
        list.clone(),
        Value::List(vec![Value::Int(1), Value::Int(9)])
    )
    .is_ok());
    assert!(check(list.clone(), Value::List(vec![Value::Int(10)])).is_err());
    assert_eq!(
        check(list, Value::List(vec![Value::Int(1); MAX_LIST + 1])),
        Err(Invalid::TooMany)
    );
}

#[test]
fn colors_chords_paths() {
    let c = |s: &str| check(Kind::Color, Value::Text(s.into()));
    assert_eq!(c("#AbCdEf"), Ok(Value::Text("#abcdef".into())));
    assert!(c("#abcdef12").is_ok() && c("accent").is_ok() && c("red_bg").is_ok());
    for bad in ["#abc", "#ggggggg", "", "Red!", "1red", "#12345"] {
        assert!(c(bad).is_err(), "{bad}");
    }
    let k = |s: &str| check(Kind::Chord, Value::Text(s.into()));
    assert_eq!(k("Shift+Ctrl+T"), Ok(Value::Text("ctrl+shift+t".into())));
    assert_eq!(k(""), Ok(Value::Text(String::new())));
    assert_eq!(k("f5"), Ok(Value::Text("f5".into())));
    assert_eq!(k("ctrl+,"), Ok(Value::Text("ctrl+,".into())));
    for bad in [
        "ctrl+",
        "ctrl+ctrl+a",
        "ctrl+shift",
        "+a",
        "ctrl++",
        "a b",
        "ctrl+x+y",
        &"a+".repeat(40),
    ] {
        assert!(k(bad).is_err(), "{bad}");
    }
    assert!(check(Kind::Path, Value::Text("~/a b/c".into())).is_ok());
    assert!(check(Kind::Path, Value::Text("a\0b".into())).is_err());
    assert_eq!(
        check(Kind::Path, Value::Text("a".repeat(5000))),
        Err(Invalid::TooLong)
    );
}

#[test]
fn custom_takes_plain_data_within_limits() {
    let k = Kind::Custom(ViewId("a.b".into()));
    let deep = (0..8).fold(Value::Int(1), |v, _| Value::List(vec![v]));
    assert_eq!(check(k.clone(), deep), Err(Invalid::TooDeep));
    assert!(check(
        k.clone(),
        Value::List(vec![Value::Text("x".into()), Value::Float(1.5)])
    )
    .is_ok());
    assert_eq!(check(k, Value::Float(f64::NAN)), Err(Invalid::NotFinite));
}

// -- store ----------------------------------------------------------------------------------

#[test]
fn get_set_reset() {
    let s = schema();
    let mut st = Store::new(&s);
    assert_eq!(st.get_int("terminal.font_size"), 14);
    assert!(st.is_default("terminal.font_size"));
    st.set(&s, "terminal.font_size", Value::Int(20)).unwrap();
    assert_eq!(st.get_int("terminal.font_size"), 20);
    assert!(!st.is_default("terminal.font_size"));
    assert_eq!(st.take_changes(), ["terminal.font_size"]);
    assert!(st.take_changes().is_empty());
    // Setting the default again removes the value and counts as a change.
    st.set(&s, "terminal.font_size", Value::Int(14)).unwrap();
    assert!(st.is_default("terminal.font_size"));
    assert_eq!(st.take_changes(), ["terminal.font_size"]);
    // The same value again is no change.
    st.set(&s, "terminal.font_size", Value::Int(14)).unwrap();
    assert!(st.take_changes().is_empty());
    st.set(&s, "terminal.bell", Value::Bool(false)).unwrap();
    st.reset("terminal.bell");
    assert!(st.get_bool("terminal.bell"));
}

#[test]
fn set_refuses_what_does_not_fit() {
    let s = schema();
    let mut st = Store::new(&s);
    assert_eq!(
        st.set(&s, "nope", Value::Bool(true)),
        Err(Invalid::UnknownKey)
    );
    assert!(st.set(&s, "terminal.font_size", Value::Int(1000)).is_err());
    assert!(st
        .set(&s, "terminal.cursor", Value::Text("star".into()))
        .is_err());
    assert!(st.set(&s, "terminal.scale", Value::Float(9.0)).is_err());
    assert!(st.take_changes().is_empty());
    assert_eq!(st.get_int("terminal.font_size"), 14);
    assert_eq!(st.get("nope"), &Value::Bool(false));
    assert!(st.try_get("nope").is_none());
}

#[test]
fn a_policy_pin_beats_the_user_and_is_never_written() {
    let s = schema();
    let mut st = Store::new(&s);
    st.set(&s, "terminal.cursor", Value::Text("bar".into()))
        .unwrap();
    assert_eq!(
        st.pin(&s, "terminal.bell", Value::Bool(false)),
        Err(Invalid::NotLockable)
    );
    st.pin(&s, "terminal.cursor", Value::Text("block".into()))
        .unwrap();
    assert!(st.is_pinned("terminal.cursor"));
    assert_eq!(st.get_text("terminal.cursor"), "block");
    assert_eq!(
        st.set(&s, "terminal.cursor", Value::Text("bar".into())),
        Err(Invalid::Locked)
    );
    // The user's own value stays in the file.
    assert!(st.to_toml().contains("cursor = \"bar\""));
    st.unpin_all();
    assert_eq!(st.get_text("terminal.cursor"), "bar");
}

#[test]
fn only_non_default_values_are_written() {
    let s = schema();
    let mut st = Store::new(&s);
    assert_eq!(st.to_toml(), "");
    st.set(&s, "terminal.font_size", Value::Int(20)).unwrap();
    st.set(&s, "terminal.bell", Value::Bool(true)).unwrap();
    st.set(&s, "ai.hosts", Value::List(vec![Value::Text("a".into())]))
        .unwrap();
    assert_eq!(
        st.to_toml(),
        "[ai]\nhosts = [\"a\"]\n\n[terminal]\nfont_size = 20\n"
    );
}

#[test]
fn round_trip_of_every_kind() {
    let s = schema();
    let mut st = Store::new(&s);
    let tricky = "quote \" back \\ nl \n tab \t bell \u{7} ünï €  日本 😀";
    let sets = [
        ("terminal.font_size", Value::Int(6)),
        ("terminal.scale", Value::Float(2.5)),
        ("terminal.bell", Value::Bool(false)),
        ("terminal.shell", Value::Text("/bin/zsh".into())),
        ("terminal.cursor", Value::Text("bar".into())),
        (
            "ai.hosts",
            Value::List(vec![Value::Text("a\tb".into()), Value::Text("b".into())]),
        ),
        ("ai.color", Value::Text("#ff00aa".into())),
        ("ai.chord", Value::Text("alt+x".into())),
        ("ai.dir", Value::Text("~/x y".into())),
        (
            "ai.table",
            Value::List(vec![
                Value::List(vec![Value::Int(1), Value::Float(1e-7)]),
                Value::Bool(true),
                Value::Float(1e21),
                Value::Text(String::new()),
                Value::Text(tricky.into()),
            ]),
        ),
    ];
    for (k, v) in &sets {
        st.set(&s, k, v.clone())
            .unwrap_or_else(|e| panic!("{k}: {e}"));
    }
    let text = st.to_toml();
    let (back, issues) = Store::from_toml(&s, &text);
    assert!(issues.is_empty(), "{issues:?}\n{text}");
    for (k, v) in &sets {
        assert_eq!(back.get(k), v, "{k}\n{text}");
    }
    assert_eq!(back.to_toml(), text);
}

#[test]
fn float_edge_values_round_trip() {
    let s = Schema::builder()
        .section(Section::new("s", "m", "t", 0).item(Item::new(
            "a.f",
            "t",
            Kind::Float {
                min: -1e300,
                max: 1e300,
                step: 1.0,
            },
            Value::Float(0.0),
        )))
        .build()
        .unwrap();
    for f in [
        1.0,
        -2.5,
        1e-300,
        123456789.125,
        f64::MIN_POSITIVE,
        1e21,
        -1e299,
        0.1 + 0.2,
    ] {
        let mut st = Store::new(&s);
        st.set(&s, "a.f", Value::Float(f)).unwrap();
        let (back, issues) = Store::from_toml(&s, &st.to_toml());
        assert!(issues.is_empty());
        assert_eq!(back.get_float("a.f"), f);
    }
}

#[test]
fn secrets_are_never_written_or_read() {
    let s = schema();
    let mut st = Store::new(&s);
    st.set(&s, "ai.key", Value::Text("hunter2".into())).unwrap();
    assert_eq!(st.get_text("ai.key"), "hunter2");
    assert!(!st.to_toml().contains("hunter2"));
    let (back, issues) = Store::from_toml(&s, "[ai]\nkey = \"hunter2\"\n");
    assert_eq!(back.get_text("ai.key"), "");
    assert_eq!(issues[0].kind, IssueKind::Invalid(Invalid::Secret));
}

fn kinds(issues: &[Issue]) -> Vec<&IssueKind> {
    issues.iter().map(|i| &i.kind).collect()
}

#[test]
fn unknown_keys_are_reported_and_kept() {
    let s = schema();
    let text = "[terminal]\nfont_size = 20\nfuture = \"x\"\n\n[plugin.alarm]\nlevel = 3\n";
    let (mut st, issues) = Store::from_toml(&s, text);
    assert_eq!(
        issues
            .iter()
            .map(|i| (i.line, i.key.as_deref().unwrap()))
            .collect::<Vec<_>>(),
        [(3, "terminal.future"), (6, "plugin.alarm.level")]
    );
    assert!(issues.iter().all(|i| i.kind == IssueKind::UnknownKey));
    assert_eq!(st.get_int("terminal.font_size"), 20);
    // Written back, so a module that is off keeps its settings.
    let out = st.to_toml();
    assert!(out.contains("future = \"x\"") && out.contains("[plugin.alarm]\nlevel = 3"));
    let (again, _) = Store::from_toml(&s, &out);
    assert_eq!(again.unknown().count(), 2);
    st.forget_unknown();
    assert!(!st.to_toml().contains("future"));
    assert!(st
        .take_changes()
        .contains(&"plugin.alarm.level".to_string()));
}

#[test]
fn sync_moves_values_with_their_modules() {
    let mut s = schema();
    let mut st = Store::new(&s);
    st.set(&s, "ai.color", Value::Text("#112233".into()))
        .unwrap();
    s.remove_owner(&ModuleId("ai".into()));
    assert!(st.sync(&s).is_empty());
    assert_eq!(st.unknown().count(), 1);
    assert!(st.to_toml().contains("color = \"#112233\""));
    // The module comes back: the value is taken over again.
    s.add_section(Section::new("ai", "ai", "t", 5).item(Item::new(
        "ai.color",
        "c",
        Kind::Color,
        Value::Text("accent".into()),
    )))
    .unwrap();
    assert!(st.sync(&s).is_empty());
    assert_eq!(st.get_text("ai.color"), "#112233");
    assert_eq!(st.unknown().count(), 0);
}

#[test]
fn bad_values_fall_back_to_the_default_with_an_issue() {
    let s = schema();
    let text = "[terminal]\nfont_size = 5000\nbell = \"yes\"\ncursor = \"star\"\nscale = 2\n";
    let (st, issues) = Store::from_toml(&s, text);
    assert_eq!(issues.len(), 3);
    assert!(issues
        .iter()
        .all(|i| matches!(i.kind, IssueKind::Invalid(_))));
    assert_eq!(st.get_int("terminal.font_size"), 14);
    assert!(st.get_bool("terminal.bell"));
    assert_eq!(st.get_float("terminal.scale"), 2.0);
    assert!(issues[0]
        .to_string()
        .starts_with("line 2: terminal.font_size: value refused"));
}

#[test]
fn a_default_value_in_the_file_is_not_kept() {
    let s = schema();
    let (mut st, issues) = Store::from_toml(&s, "[terminal]\nfont_size = 14\n");
    assert!(issues.is_empty());
    assert!(st.take_changes().is_empty());
    assert_eq!(st.to_toml(), "");
}

#[test]
fn syntax_problems_are_reported_with_their_line() {
    let s = schema();
    let text = "x\n[terminal]\nfont_size = \n bell = maybe\n\"q\" = 1\nname = {a=1}\n[[t]]\nshell = \"\"\"a\"\"\"\ncursor = 'bar' junk\nscale = inf\n";
    let (st, issues) = Store::from_toml(&s, text);
    let lines: Vec<_> = issues.iter().map(|i| i.line).collect();
    assert_eq!(lines, [1, 3, 4, 5, 6, 7, 8, 9, 10], "{issues:?}");
    assert!(issues
        .iter()
        .all(|i| matches!(i.kind, IssueKind::Syntax(_))));
    assert_eq!(st.get_int("terminal.font_size"), 14);
    assert_eq!(st.to_toml(), "");
}

#[test]
fn keys_below_a_broken_header_do_not_land_in_the_table_before() {
    let s = schema();
    let (st, issues) = Store::from_toml(
        &s,
        "[terminal]\nbell = false\n[ai\nkey2 = 1\n[terminal]\nfont_size = 9\n",
    );
    assert_eq!(issues.len(), 2);
    assert!(!st.get_bool("terminal.bell"));
    assert_eq!(st.get_int("terminal.font_size"), 9);
    let (_, issues) = Store::from_toml(&s, "[ai\nbell = false\n");
    assert_eq!(issues.len(), 2, "{issues:?}");
}

#[test]
fn duplicates_and_key_table_conflicts() {
    let s = schema();
    let (st, issues) = Store::from_toml(&s, "[terminal]\nfont_size = 9\nfont_size = 10\n");
    assert_eq!(kinds(&issues), [&IssueKind::Duplicate]);
    assert_eq!(st.get_int("terminal.font_size"), 9);
    let (_, issues) = Store::from_toml(&s, "a = 1\n[a]\nb = 2\n");
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues
        .iter()
        .any(|i| matches!(i.kind, IssueKind::Syntax(_))));
    let (_, issues) = Store::from_toml(&s, "[a.b]\nc = 1\n[a]\nb = 2\n");
    assert!(
        issues
            .iter()
            .any(|i| matches!(i.kind, IssueKind::Syntax(_))),
        "{issues:?}"
    );
}

#[test]
fn the_reader_accepts_what_toml_files_look_like() {
    let s = schema();
    let text = "\u{feff}# settings\r\n[terminal] # the table\r\nfont_size = +1_6 # sixteen\r\nbell=false\r\nshell = 'C:\\x'\r\n[ai]\r\nhosts = [\r\n  \"a\", # first\r\n  'b',\r\n]\r\nterminal.scale = 1e0\r\n";
    let (st, issues) = Store::from_toml(&s, text);
    assert_eq!(st.get_int("terminal.font_size"), 16, "{issues:?}");
    assert!(!st.get_bool("terminal.bell"));
    assert_eq!(st.get_text("terminal.shell"), "C:\\x");
    assert_eq!(
        st.get("ai.hosts"),
        &Value::List(vec![Value::Text("a".into()), Value::Text("b".into())])
    );
    // `terminal.scale` below `[ai]` is the key `ai.terminal.scale`: unknown, kept.
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].kind, IssueKind::UnknownKey);
}

#[test]
fn string_escapes() {
    let s = schema();
    let (st, i) = Store::from_toml(&s, "[ai]\nhosts = [\"\\u00e4\\U0001F600\\t\\\"\"]\n");
    assert!(i.is_empty(), "{i:?}");
    assert_eq!(
        st.get("ai.hosts"),
        &Value::List(vec![Value::Text("ä😀\t\"".into())])
    );
    for bad in [
        "\"\\x\"",
        "\"\\u12\"",
        "\"\\ud800\"",
        "\"a\u{1}\"",
        "\"open",
        "'open",
    ] {
        let (_, i) = Store::from_toml(&s, &format!("[ai]\nhosts = [{bad}]\n"));
        assert_eq!(i.len(), 1, "{bad}: {i:?}");
    }
}

// -- hostile input ----------------------------------------------------------------------------

#[test]
fn a_huge_file_is_refused_whole() {
    let s = schema();
    let text = "x = 1\n".repeat(MAX_INPUT / 6 + 10);
    let (st, issues) = Store::from_toml(&s, &text);
    assert_eq!(kinds(&issues), [&IssueKind::TooLarge]);
    assert_eq!(st.to_toml(), "");
}

#[test]
fn deep_and_wide_arrays_and_long_lines_are_bounded() {
    let s = schema();
    let t = Instant::now();
    let deep = format!(
        "[ai]\ntable = {}{}\n",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    let (_, issues) = Store::from_toml(&s, &deep);
    assert!(!issues.is_empty());
    let long_key = format!("{} = 1\n", "k".repeat(500_000));
    let (_, issues) = Store::from_toml(&s, &long_key);
    assert_eq!(issues.len(), 1);
    let long_string = format!("[ai]\nhosts = [\"{}\"]\n", "s".repeat(500_000));
    let (_, issues) = Store::from_toml(&s, &long_string);
    assert_eq!(issues.len(), 1);
    let wide = format!("[ai]\ntable = [{}]\n", "1,".repeat(100_000));
    let (st, issues) = Store::from_toml(&s, &wide);
    assert_eq!(issues.len(), 1);
    assert_eq!(st.get("ai.table"), &Value::List(vec![]));
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn hundred_thousand_bad_lines_report_a_capped_list_quickly() {
    let s = schema();
    let t = Instant::now();
    let text = "][=\n".repeat(100_000);
    let (_, issues) = Store::from_toml(&s, &text);
    assert_eq!(issues.len(), MAX_ISSUES + 1);
    assert_eq!(issues.last().unwrap().kind, IssueKind::TooMany);
    let mut unknown = String::new();
    for i in 0..50_000 {
        unknown.push_str(&format!("u{i} = {i}\n"));
    }
    let (st, issues) = Store::from_toml(&s, &unknown);
    assert_eq!(st.unknown().count(), 1000);
    assert_eq!(issues.len(), MAX_ISSUES + 1);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

#[test]
fn nul_and_control_characters_never_panic() {
    let s = schema();
    for text in [
        "\0",
        "[\0]",
        "a = \"\0\"",
        "a\r= 1",
        "=",
        "[",
        "]",
        "[]",
        "a.=1",
        ".a=1",
        "a..b=1",
        "\u{feff}\u{feff}",
        "a = [",
        "a = [[",
        "a = 1 2",
        "a = 0x10",
        "a = 1.",
        "a = .5",
        "a = 1__0",
        "a = 9999999999999999999999",
    ] {
        let (_, issues) = Store::from_toml(&s, text);
        assert!(!issues.is_empty(), "{text:?}");
    }
}

// -- search -------------------------------------------------------------------------------------

struct En;
impl Titles for En {
    fn text(&self, _owner: &ModuleId, id: &MsgRef) -> String {
        match id.as_str() {
            "terminal-title" => "Terminal",
            "ai-title" => "Assistant",
            "font-size" => "Schriftgröße",
            "font-size-help" => "How large the text is in the terminal window",
            "scale" => "Zoom",
            "bell" => "Bell",
            "shell" => "Shell program",
            "cursor" => "Cursor shape",
            "ai-key" => "Key for the provider",
            "ai-hosts" => "Allowed hosts",
            other => other,
        }
        .to_owned()
    }
}

fn hits(q: &str) -> Vec<String> {
    search(&schema(), &En, q)
        .into_iter()
        .map(|h| h.key)
        .collect()
}

#[test]
fn search_ignores_case_and_accents() {
    assert_eq!(hits("SCHRIFTGROSSE"), ["terminal.font_size"]);
    assert_eq!(hits("schriftgröße"), ["terminal.font_size"]);
    assert_eq!(hits("schriftgrosse"), ["terminal.font_size"]);
    assert_eq!(fold("ÀÉÎÕÜ Çñ ß Łódź e\u{301}"), "aeiou cn ss lodz e");
}

#[test]
fn search_ranks_title_over_key_over_help() {
    // "shell": the title word beats the section text; "terminal" is in every terminal key.
    let h = search(&schema(), &En, "shell");
    assert_eq!(h[0].key, "terminal.shell");
    assert_eq!(h[0].field, Field::Title);
    // A prefix of the title outranks a word inside it.
    let h = hits("shell");
    assert_eq!(h.first().map(String::as_str), Some("terminal.shell"));
    // Help text finds the font size, with a lower rank than a title would.
    let h = search(&schema(), &En, "window");
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].field, Field::Help);
    // The key finds too.
    let h = search(&schema(), &En, "font_size");
    assert_eq!(h[0].key, "terminal.font_size");
}

#[test]
fn search_needs_every_word_and_orders_stably() {
    assert_eq!(hits("cursor shape"), ["terminal.cursor"]);
    assert!(hits("cursor banana").is_empty());
    assert!(hits("").is_empty());
    assert!(hits("   ").is_empty());
    // All terminal items match the section name equally: schema order.
    let all = hits("terminal");
    assert_eq!(all[0], "terminal.font_size");
    assert!(all.len() >= 5);
    // A title prefix is better than a word inside another title.
    assert_eq!(hits("ho")[0], "ai.hosts");
}

#[test]
fn search_survives_hostile_queries() {
    let q = "a ".repeat(100_000);
    let t = Instant::now();
    let _ = hits(&q);
    let _ = hits(&"é".repeat(1_000_000));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn search_through_the_store_is_the_same_function() {
    let s = schema();
    assert_eq!(Store::search(&s, &En, "bell"), search(&s, &En, "bell"));
}

#[test]
fn a_choice_without_a_colour_still_reads() {
    // Data written before choices had a colour has no `color` key.
    use serde::de::value::{Error, MapDeserializer};
    use serde::Deserialize;
    let old = [("value", "a"), ("title", "t.a")];
    let old = Choice::deserialize(MapDeserializer::<_, Error>::new(old.into_iter())).unwrap();
    assert_eq!(old, Choice::new("a", "t.a"));
    assert_eq!(old.color, None);
    assert_eq!(
        Choice::new("a", "t.a").coloured("danger").color.as_deref(),
        Some("danger")
    );
}

#[test]
fn a_button_holds_no_value_and_a_tree_holds_text() {
    assert_eq!(
        Kind::Button(None).validate(&Value::Text(String::new())),
        Ok(Value::Text(String::new()))
    );
    assert!(Kind::Button(None)
        .validate(&Value::Text("x".into()))
        .is_err());
    assert!(Kind::Button(None).validate(&Value::Bool(true)).is_err());
    assert!(Kind::Tree.validate(&Value::Text("[]".into())).is_ok());
    assert!(Kind::Tree.validate(&Value::Int(1)).is_err());
    let big = Value::Text("x".repeat(MAX_TEXT + 1));
    assert_eq!(Kind::Tree.validate(&big), Err(Invalid::TooLong));
}
