// SPDX-License-Identifier: GPL-3.0-or-later
//! Coding-agent CLIs in panes (`claude`, `codex`, `aider`, ...): which program is one, when it
//! waits for input, and the offer to resume it after a restart. The pure part; the glue is in
//! `agents_app.rs`.
//!
//! This is about programs the user runs in a terminal pane, not Patina's own AI assistant.
//!
//! * [`detect`]: the foreground program's command line against [`AGENTS`] (also through a
//!   `node`/`bun`/`python` wrapper);
//! * [`Tracker`]: working or waiting. The main signal is a typical question or approval prompt
//!   in the bottom rows ([`waiting_prompt`]) once the output has been quiet for
//!   [`PROMPT_QUIET`]. Silence alone counts only in addition, after a much longer delay that the
//!   user sets (`[notifications] agent_quiet_secs`, see [`quiet_delay`]; 0: never). Output
//!   right after the user typed in the pane (the echo) is no activity. The output is
//!   untrusted: the result only drives a marker and a notice;
//! * [`resume_offer`]: after a restart, a local pane that had a known agent in the foreground
//!   gets the offer to resume it with the command of the table; it is typed only on a click.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::session::PaneId;

/// A known coding-agent CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agent {
    /// The program's name as started (`argv[0]`'s base name, or the script of a wrapper). Also
    /// what the session file keeps.
    pub program: &'static str,
    /// The npm (or other) package folders whose script a wrapper may run (`node
    /// .../@anthropic-ai/claude-code/cli.js`): a path component that equals one of them.
    pub packages: &'static [&'static str],
    /// When set, a first argument that is not an option must be one of these (`goose session`;
    /// another program named `goose` migrates databases). No argument at all also counts.
    pub subcommands: Option<&'static [&'static str]>,
    /// The command that continues the last conversation in the same folder; `None` when there
    /// is no such flag we are sure of.
    pub resume: Option<&'static str>,
}

/// The known agents. Easy to extend: one line per program. Only resume commands that are
/// documented by the program itself; when unsure, `None` (the program is still recognised).
pub const AGENTS: &[Agent] = &[
    Agent {
        program: "claude",
        packages: &["claude-code"],
        subcommands: None,
        resume: Some("claude --continue"),
    },
    Agent {
        program: "codex",
        packages: &["codex"],
        subcommands: None,
        resume: Some("codex resume --last"),
    },
    Agent {
        program: "aider",
        packages: &["aider", "aider-chat"],
        subcommands: None,
        resume: Some("aider --restore-chat-history"),
    },
    Agent {
        program: "gemini",
        packages: &["gemini-cli"],
        subcommands: None,
        resume: None,
    },
    Agent {
        program: "opencode",
        packages: &["opencode-ai"],
        subcommands: None,
        resume: Some("opencode --continue"),
    },
    Agent {
        program: "goose",
        packages: &[],
        subcommands: Some(&["session"]),
        resume: Some("goose session --resume"),
    },
    Agent {
        program: "cursor-agent",
        packages: &[],
        subcommands: None,
        resume: None,
    },
    Agent {
        program: "qwen",
        packages: &["qwen-code"],
        subcommands: None,
        resume: None,
    },
];

/// Interpreters whose script decides which program runs.
const WRAPPERS: [&str; 4] = ["node", "nodejs", "bun", "python"];

/// The agent of program name `program` (as kept in the session file).
pub fn by_program(program: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|agent| agent.program == program)
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `python3`, `python3.12`: `python`.
fn wrapper(name: &str) -> bool {
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    WRAPPERS.contains(&name)
}

/// The agent whose program `argv` (a command line from `/proc`) is: by its name, or for an
/// interpreter (`node`, `bun`, `python3`) by its script's name or package folder.
pub fn detect(argv: &[String]) -> Option<&'static Agent> {
    let first = argv.first()?;
    let name = base_name(first).trim_start_matches('-');
    if let Some(agent) = by_program(name) {
        return accepts(agent, &argv[1..]).then_some(agent);
    }
    if !wrapper(name) {
        return None;
    }
    // The script: the first argument that is not an option (`node --no-warnings cli.js`).
    let index = argv[1..].iter().position(|arg| !arg.starts_with('-'))? + 1;
    let script = &argv[index];
    let stem = base_name(script);
    let stem = [".js", ".mjs", ".cjs", ".py"]
        .iter()
        .find_map(|ext| stem.strip_suffix(ext))
        .unwrap_or(stem);
    let agent = by_program(stem).or_else(|| package_of(script))?;
    accepts(agent, &argv[index + 1..]).then_some(agent)
}

/// The agent whose package folder holds `script`: a path component that names it, below a
/// `node_modules` or `site-packages` folder (a project folder of the same name does not count).
fn package_of(script: &str) -> Option<&'static Agent> {
    let parts: Vec<&str> = script.split('/').collect();
    let installed = |index: usize| {
        parts[..index]
            .iter()
            .any(|part| *part == "node_modules" || *part == "site-packages")
    };
    AGENTS.iter().find(|agent| {
        parts
            .iter()
            .enumerate()
            .any(|(index, part)| agent.packages.contains(part) && installed(index))
    })
}

/// Whether the arguments fit the agent's sub-commands (see [`Agent::subcommands`]).
fn accepts(agent: &Agent, args: &[String]) -> bool {
    let Some(allowed) = agent.subcommands else {
        return true;
    };
    match args.iter().find(|arg| !arg.starts_with('-')) {
        Some(first) => allowed.contains(&first.as_str()),
        None => true,
    }
}

/// Most bottom rows looked at for a question.
const PROMPT_ROWS: usize = 8;
/// A longer row is output, not a question.
const MAX_PROMPT_CHARS: usize = 200;

/// Whether the visible bottom rows (`screen`, top to bottom, one per line) show a typical
/// question or approval prompt of an agent. Conservative: a short list of phrases, only in the
/// last non-empty rows, only rows of question length. Untrusted text: the answer only drives
/// a marker.
pub fn waiting_prompt(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .map(clean_row)
        .filter(|row| !row.is_empty())
        .take(PROMPT_ROWS)
        .filter(|row| row.chars().count() <= MAX_PROMPT_CHARS)
        .any(|row| prompt_row(&row.to_lowercase()))
}

/// A row without the frame characters of a TUI box and the blanks around it.
fn clean_row(row: &str) -> String {
    row.chars()
        .map(|c| {
            if ('\u{2500}'..='\u{259f}').contains(&c) || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// One (lower-case, cleaned) row against the phrases.
fn prompt_row(row: &str) -> bool {
    const ANYWHERE: [&str; 9] = [
        "(y/n)",
        "[y/n]",
        "(yes/no)",
        "[yes/no]",
        "(y)es/(n)o",
        "do you want to proceed?",
        "press enter to continue",
        "press enter to confirm",
        "waiting for user confirmation",
    ];
    if ANYWHERE.iter().any(|phrase| row.contains(phrase)) {
        return true;
    }
    // A numbered choice whose first option is "Yes", after a selection marker.
    let choice = row.trim_start_matches(['❯', '›', '>', '▶', '→', '*', ' ']);
    let yes = choice
        .strip_prefix("1. yes")
        .or_else(|| choice.strip_prefix("1) yes"))
        .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()));
    if choice.len() < row.len() && yes {
        return true;
    }
    // A short question that asks for permission.
    let question = row.trim_start_matches(['▌', '│', '?', ' ']);
    question.ends_with('?')
        && ["do you want to ", "allow ", "approve "]
            .iter()
            .any(|start| question.starts_with(start))
}

/// Output quiet this long while the bottom rows show a question: the agent waits.
pub const PROMPT_QUIET: Duration = Duration::from_secs(1);

/// The delay after which silence alone makes an agent wait, from `[notifications]
/// agent_quiet_secs`: `None` for 0 (silence never counts). The config keeps the value at 0 or
/// in `MIN_AGENT_QUIET_SECS..=MAX_AGENT_QUIET_SECS`; a smaller value here is raised to
/// the minimum all the same, so silence never decides quickly.
pub fn quiet_delay(secs: u32) -> Option<Duration> {
    (secs > 0).then(|| {
        Duration::from_secs(u64::from(secs.clamp(
            crate::config::MIN_AGENT_QUIET_SECS,
            crate::config::MAX_AGENT_QUIET_SECS,
        )))
    })
}
/// Output this soon after the user typed in the pane is the echo, not the agent's work.
pub const ECHO: Duration = Duration::from_millis(800);

/// What an agent does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    Waiting,
}

/// An agent in a pane's foreground and what it does (times injected, for tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tracker {
    pub agent: &'static Agent,
    state: State,
    /// When `state` began.
    since: Instant,
    /// The agent's own last output (the echo of typing is not).
    last_output: Instant,
    /// The last change of the screen (any output, also the echo).
    last_change: Instant,
    /// The bottom rows were read after `last_change`: reading them again tells nothing new.
    screened: bool,
    last_typed: Option<Instant>,
}

impl Tracker {
    /// The agent was seen in the foreground at `now` (it just printed something): working.
    pub fn new(agent: &'static Agent, now: Instant) -> Self {
        Self {
            agent,
            state: State::Working,
            since: now,
            last_output: now,
            last_change: now,
            screened: false,
            last_typed: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Since when it is in its state.
    pub fn since(&self) -> Instant {
        self.since
    }

    /// The user typed in the pane at `now`.
    pub fn typed(&mut self, now: Instant) {
        self.last_typed = Some(now);
    }

    /// Output arrived at `now`. The echo of typed keys does not count. True when it went from
    /// waiting back to working.
    pub fn output(&mut self, now: Instant) -> bool {
        // Whatever it is, the screen changed: the bottom rows are worth a new look.
        self.last_change = now;
        self.screened = false;
        if self
            .last_typed
            .is_some_and(|typed| now.saturating_duration_since(typed) < ECHO)
        {
            return false;
        }
        self.last_output = now;
        if self.state == State::Waiting {
            self.state = State::Working;
            self.since = now;
            return true;
        }
        false
    }

    /// Whether a look at the bottom rows could change the state now (worth reading the screen):
    /// working, the screen has been still for [`PROMPT_QUIET`], and it was not read since it
    /// last changed (an unchanged screen is read once, not on every tick).
    pub fn wants_screen(&self, now: Instant) -> bool {
        self.state == State::Working
            && !self.screened
            && now.saturating_duration_since(self.last_change) >= PROMPT_QUIET
    }

    /// Time passed. `prompt`: the bottom rows were read (see [`Self::wants_screen`]) and do
    /// (`Some(true)`) or do not show a question; `None`: not read. `quiet`: the delay after
    /// which silence alone counts ([`quiet_delay`]; `None`: never). True when it just began to
    /// wait.
    pub fn tick(&mut self, now: Instant, prompt: Option<bool>, quiet: Option<Duration>) -> bool {
        if self.state == State::Waiting {
            return false;
        }
        if prompt.is_some() {
            self.screened = true;
        }
        let silent = now.saturating_duration_since(self.last_output);
        let asks = prompt == Some(true) && silent >= PROMPT_QUIET;
        if asks || quiet.is_some_and(|quiet| silent >= quiet) {
            self.state = State::Waiting;
            self.since = now;
            return true;
        }
        false
    }
}

/// Looks at the foreground program of a pane at most this often ...
pub const LOOK_GAP: Duration = Duration::from_secs(1);
/// ... and this many times per foreground program (the first look may come before `exec`).
pub const MAX_LOOKS: u8 = 3;

/// The agent state of a pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneAgent {
    /// The agent in its foreground, if one is.
    pub tracker: Option<Tracker>,
    /// How often the current foreground program was looked at, and when last.
    looks: u8,
    looked_at: Option<Instant>,
    /// After a restart: the agent to offer to resume (see [`resume_offer`]).
    pub resume: Option<&'static Agent>,
    /// The folder it ran in: the resume command is only typed while the shell is still there
    /// (see [`same_folder`]).
    pub resume_in: Option<std::path::PathBuf>,
}

impl PaneAgent {
    /// The shell is in front again (or the detection is off): no agent, the next foreground
    /// program is looked at anew.
    pub fn forget(&mut self) {
        self.tracker = None;
        self.looks = 0;
        self.looked_at = None;
    }

    /// Whether the foreground program may be looked at now; counts the look.
    pub fn may_look(&mut self, now: Instant) -> bool {
        if self.looks >= MAX_LOOKS
            || self
                .looked_at
                .is_some_and(|at| now.saturating_duration_since(at) < LOOK_GAP)
        {
            return false;
        }
        self.looks += 1;
        self.looked_at = Some(now);
        true
    }

    /// The program of the agent in its foreground (what the session keeps).
    pub fn program(&self) -> Option<&'static str> {
        self.tracker.map(|tracker| tracker.agent.program)
    }
}

/// The agent to offer to resume in a restored pane: the saved program (`saved`) is a known
/// agent with a resume command, the pane is local (`remote`: a host pane, never), and its shell
/// started in the saved folder (`started_in` equals `saved_cwd`; a folder that is gone gave the
/// home folder, where resuming would pick another conversation).
pub fn resume_offer(
    saved: Option<&str>,
    remote: bool,
    saved_cwd: Option<&str>,
    started_in: Option<&Path>,
) -> Option<&'static Agent> {
    if remote {
        return None;
    }
    let agent = by_program(saved?)?;
    agent.resume?;
    let saved_cwd = Path::new(saved_cwd?);
    (started_in? == saved_cwd).then_some(agent)
}

/// Is the shell's folder now (`now`, `/proc/<pid>/cwd`) still the folder the agent ran in
/// (`ran_in`)? Either unknown: no. The saved folder is also compared after resolving its links,
/// as the kernel reports the resolved path.
pub fn same_folder(ran_in: Option<&Path>, now: Option<&Path>) -> bool {
    let (Some(ran_in), Some(now)) = (ran_in, now) else {
        return false;
    };
    ran_in == now || std::fs::canonicalize(ran_in).is_ok_and(|resolved| resolved == now)
}

/// The text of an agent's state.
fn state_text(state: State) -> &'static str {
    match state {
        State::Working => crate::modules::agents::t("working"),
        State::Waiting => crate::modules::agents::t("waiting-for-input"),
    }
}

/// An agent as the palette lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    pub pane: PaneId,
    pub program: &'static str,
    pub state: State,
    /// Where it runs (window, tab, pane name), already masked in presentation mode.
    pub place: String,
    /// How long it is in its state, as text.
    pub since: String,
}

/// The palette entries of the running agents: "Coding agent: claude · waiting for input", the
/// place and since when as the hint. Choosing one shows the pane.
pub fn palette_entries(agents: &[AgentInfo], out: &mut Vec<crate::palette_entries::PaletteEntry>) {
    use crate::palette_entries::{Command, Kind, PaletteEntry};
    for agent in agents {
        out.push(PaletteEntry {
            dimmed: false,
            id: format!("agent:{}", agent.pane),
            kind: Kind::Agent,
            title: format!(
                "{} · {}",
                crate::modules::agents::ta("coding-agent-program", &[("program", agent.program)]),
                state_text(agent.state)
            ),
            alt_title: None,
            hint: Some(format!("{} · {}", agent.place, agent.since)),
            shortcut: None,
            command: Command::ShowPane(agent.pane),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    fn program(line: &str) -> Option<&'static str> {
        detect(&argv(line)).map(|agent| agent.program)
    }

    #[test]
    fn programs_are_recognised_by_name_and_path() {
        assert_eq!(program("claude"), Some("claude"));
        assert_eq!(program("/usr/bin/claude --model opus"), Some("claude"));
        assert_eq!(program("/home/u/.local/bin/codex"), Some("codex"));
        assert_eq!(program("aider --model x"), Some("aider"));
        assert_eq!(program("gemini"), Some("gemini"));
        assert_eq!(program("opencode"), Some("opencode"));
        assert_eq!(program("cursor-agent"), Some("cursor-agent"));
        assert_eq!(program("qwen"), Some("qwen"));
        // Not an agent.
        assert_eq!(program("vim"), None);
        assert_eq!(program("bash"), None);
        assert_eq!(program("claudette"), None);
        assert_eq!(program("/opt/claude/bin/vim"), None);
        assert_eq!(detect(&[]), None);
    }

    #[test]
    fn wrappers_are_looked_through() {
        assert_eq!(program("node /usr/bin/gemini"), Some("gemini"));
        assert_eq!(
            program("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"),
            Some("claude")
        );
        assert_eq!(
            program("/usr/bin/node --no-warnings /usr/lib/node_modules/@openai/codex/bin/codex.js"),
            Some("codex")
        );
        assert_eq!(
            program("node /x/lib/node_modules/@google/gemini-cli/dist/index.js"),
            Some("gemini")
        );
        assert_eq!(program("python3 /home/u/.local/bin/aider"), Some("aider"));
        assert_eq!(
            program("python3.12 /home/u/.local/bin/aider"),
            Some("aider")
        );
        assert_eq!(
            program("bun /x/node_modules/@qwen-code/qwen-code/cli.js"),
            Some("qwen")
        );
        // Other scripts are not.
        assert_eq!(program("node server.js"), None);
        // A project folder named like a package is not the package.
        assert_eq!(program("node /home/u/codex/server.js"), None);
        assert_eq!(program("node /x/qwen-code/cli.js"), None);
        assert_eq!(program("python3 manage.py runserver"), None);
        assert_eq!(program("node"), None);
        assert_eq!(program("node --inspect"), None);
    }

    #[test]
    fn subcommands_keep_namesakes_out() {
        assert_eq!(program("goose"), Some("goose"));
        assert_eq!(program("goose session"), Some("goose"));
        assert_eq!(program("goose session --resume"), Some("goose"));
        // The database migration tool of the same name.
        assert_eq!(program("goose postgres dbstring up"), None);
        assert_eq!(program("goose -dir migrations up"), None);
    }

    #[test]
    fn every_entry_is_unique_and_resume_commands_start_with_the_program() {
        for (index, agent) in AGENTS.iter().enumerate() {
            assert!(
                AGENTS[..index]
                    .iter()
                    .all(|other| other.program != agent.program),
                "{} twice",
                agent.program
            );
            if let Some(resume) = agent.resume {
                assert!(resume.starts_with(agent.program), "{resume}");
                assert!(resume
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " -".contains(c)));
            }
        }
    }

    #[test]
    fn questions_are_recognised() {
        for screen in [
            "some output\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n",
            "│ Do you want to make this edit to main.rs? │\n│ ❯ 1. Yes │\n│   2. No  │",
            "Add file to the chat? (Y)es/(N)o/(D)on't ask again [Yes]:",
            "Continue? [Y/n]",
            "Overwrite? (y/n)",
            "▌Allow command?\n▌ > Yes  No",
            "Allow execution of: 'ls'?",
            "Press Enter to continue",
            "  › 1. Yes, proceed\n    2. No",
            "⠏ Waiting for user confirmation...",
        ] {
            assert!(waiting_prompt(screen), "{screen:?}");
        }
    }

    #[test]
    fn ordinary_and_hostile_output_is_no_question() {
        for screen in [
            "",
            "Compiling patina v2.1.0\nFinished release",
            "Allowed origins: *",
            "allow-list updated",
            "Do you want to know more? Read the docs.",
            "1. Yes is the first item of my list",
            "> 1. Yesterday",
            "✻ Thinking… (12s · esc to interrupt)",
            "approve the PR when ready",
        ] {
            assert!(!waiting_prompt(screen), "{screen:?}");
        }
        // Only the last rows count: a question far above the bottom is old.
        let old = format!("Overwrite? (y/n)\n{}", "line\n".repeat(20));
        assert!(!waiting_prompt(&old));
        // A huge row is output, not a question.
        let long = format!("{} (y/n)", "x".repeat(500));
        assert!(!waiting_prompt(&long));
        // Control characters and escape sequences do not hide or make up a question.
        assert!(waiting_prompt("\u{1b}[1mContinue? [Y/n]\u{1b}[0m"));
        assert!(!waiting_prompt("\u{7}\u{1b}"));
    }

    fn claude() -> &'static Agent {
        by_program("claude").unwrap()
    }

    /// The default delay of `[notifications] agent_quiet_secs`.
    fn default_quiet() -> Option<Duration> {
        quiet_delay(crate::config::DEFAULT_AGENT_QUIET_SECS)
    }

    #[test]
    fn a_question_makes_it_wait_quickly_and_output_makes_it_work() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let quiet = default_quiet();
        let mut tracker = Tracker::new(claude(), t0);
        assert_eq!(tracker.state(), State::Working);
        // Still printing: the screen is not read, a question does not count yet.
        assert!(!tracker.wants_screen(at(500)));
        assert!(!tracker.tick(at(500), None, quiet), "still printing");
        assert!(tracker.wants_screen(at(1_000)));
        assert!(tracker.tick(at(1_000), Some(true), quiet), "a question");
        assert_eq!(tracker.state(), State::Waiting);
        assert_eq!(tracker.since(), at(1_000));
        assert!(!tracker.wants_screen(at(2_000)), "already waiting");
        assert!(!tracker.tick(at(9_000), Some(true), quiet), "told once");
        // The echo of typing is no work.
        tracker.typed(at(10_000));
        assert!(!tracker.output(at(10_100)));
        assert_eq!(tracker.state(), State::Waiting);
        // The agent's own output later is.
        assert!(tracker.output(at(12_000)));
        assert_eq!(tracker.state(), State::Working);
        assert_eq!(tracker.since(), at(12_000));
        assert!(!tracker.output(at(12_500)), "already working");
        // Spinner output keeps it working, also for longer than the silence delay.
        for ms in (13_000..130_000).step_by(500) {
            tracker.output(at(ms));
            assert!(!tracker.wants_screen(at(ms + 100)));
            assert!(!tracker.tick(at(ms + 100), None, quiet));
        }
    }

    #[test]
    fn silence_alone_counts_only_after_the_configured_delay() {
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let mut tracker = Tracker::new(claude(), t0);
        let quiet = default_quiet();
        assert_eq!(quiet, Some(Duration::from_secs(60)));
        // The screen is read once after it went still, and shows no question.
        assert!(tracker.wants_screen(at(1)));
        assert!(!tracker.tick(at(1), Some(false), quiet));
        // An unchanged screen is not read again.
        assert!(!tracker.wants_screen(at(2)));
        // Five seconds of silence are no longer enough, nor 59.
        assert!(!tracker.tick(at(5), None, quiet));
        assert!(!tracker.tick(at(59), None, quiet));
        assert!(tracker.tick(at(60), None, quiet), "quiet for the delay");
        assert_eq!(tracker.state(), State::Waiting);
        // Another delay.
        let mut tracker = Tracker::new(claude(), t0);
        let quiet = quiet_delay(300);
        assert!(!tracker.tick(at(299), None, quiet));
        assert!(tracker.tick(at(300), None, quiet));
    }

    #[test]
    fn zero_means_silence_never_counts_but_a_question_still_does() {
        assert_eq!(quiet_delay(0), None);
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let mut tracker = Tracker::new(claude(), t0);
        assert!(!tracker.tick(at(1), Some(false), None));
        assert!(!tracker.tick(at(24 * 3600), None, None), "silent for a day");
        assert_eq!(tracker.state(), State::Working);
        // The question appears (new output changes the screen): read again, it waits.
        tracker.output(at(24 * 3600 + 1));
        assert!(!tracker.wants_screen(at(24 * 3600 + 1)));
        assert!(tracker.wants_screen(at(24 * 3600 + 2)));
        assert!(tracker.tick(at(24 * 3600 + 2), Some(true), None));
    }

    #[test]
    fn a_question_that_arrives_with_the_echo_is_still_read() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut tracker = Tracker::new(claude(), t0);
        assert!(!tracker.tick(at(1_000), Some(false), None));
        // The user presses Enter; the agent answers with a question inside the echo window.
        tracker.typed(at(5_000));
        assert!(!tracker.output(at(5_300)));
        assert!(!tracker.wants_screen(at(5_800)), "the screen just changed");
        assert!(tracker.wants_screen(at(6_300)));
        assert!(tracker.tick(at(6_300), Some(true), None));
    }

    #[test]
    fn the_silence_delay_is_never_short() {
        use crate::config::{MAX_AGENT_QUIET_SECS, MIN_AGENT_QUIET_SECS};
        assert_eq!(
            quiet_delay(1),
            Some(Duration::from_secs(MIN_AGENT_QUIET_SECS.into()))
        );
        assert_eq!(
            quiet_delay(u32::MAX),
            Some(Duration::from_secs(MAX_AGENT_QUIET_SECS.into()))
        );
        assert_eq!(quiet_delay(90), Some(Duration::from_secs(90)));
        assert!(Duration::from_secs(MIN_AGENT_QUIET_SECS.into()) > PROMPT_QUIET * 5);
    }

    #[test]
    fn looks_at_the_foreground_are_bounded() {
        let t0 = Instant::now();
        let mut pane = PaneAgent::default();
        assert!(pane.may_look(t0));
        assert!(!pane.may_look(t0 + Duration::from_millis(500)));
        assert!(pane.may_look(t0 + Duration::from_secs(1)));
        assert!(pane.may_look(t0 + Duration::from_secs(2)));
        assert!(!pane.may_look(t0 + Duration::from_secs(3)), "three looks");
        pane.forget();
        assert!(pane.may_look(t0 + Duration::from_secs(4)));
        assert_eq!(pane.program(), None);
        pane.tracker = Some(Tracker::new(claude(), t0));
        assert_eq!(pane.program(), Some("claude"));
    }

    #[test]
    fn resume_is_offered_only_for_local_known_agents_in_their_folder() {
        let dir = Some(Path::new("/home/u/project"));
        let offer =
            |saved, remote, cwd| resume_offer(saved, remote, cwd, dir).map(|agent| agent.program);
        assert_eq!(
            offer(Some("claude"), false, Some("/home/u/project")),
            Some("claude")
        );
        assert_eq!(
            offer(Some("codex"), false, Some("/home/u/project")),
            Some("codex")
        );
        // A host pane: never.
        assert_eq!(offer(Some("claude"), true, Some("/home/u/project")), None);
        // Unknown programs or none.
        assert_eq!(offer(Some("vim"), false, Some("/home/u/project")), None);
        assert_eq!(
            offer(
                Some("claude --continue; rm -rf ~"),
                false,
                Some("/home/u/project")
            ),
            None
        );
        assert_eq!(offer(None, false, Some("/home/u/project")), None);
        // A known agent without a resume command.
        assert_eq!(offer(Some("gemini"), false, Some("/home/u/project")), None);
        // Another folder (the saved one is gone, the shell started at home), or none.
        assert_eq!(offer(Some("claude"), false, Some("/home/u/gone")), None);
        assert_eq!(offer(Some("claude"), false, None), None);
        assert_eq!(resume_offer(Some("claude"), false, Some("/x"), None), None);
    }

    #[test]
    fn palette_entries_name_the_program_and_show_the_pane() {
        let infos = [AgentInfo {
            pane: 7,
            program: "claude",
            state: State::Waiting,
            place: "2: build".into(),
            since: "since 0:42".into(),
        }];
        let mut out = Vec::new();
        palette_entries(&infos, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Coding agent: claude · waiting for input");
        assert_eq!(out[0].hint.as_deref(), Some("2: build · since 0:42"));
        assert_eq!(out[0].command, crate::palette_entries::Command::ShowPane(7));
    }
}
