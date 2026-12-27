// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "github": shows the pull request and the CI status of the branch in the focused
//! pane as a hint in the header, such as `owner/repo · PR #12 open · CI passed` (plugin API 2).
//!
//! With the right `pane.git` the `status` and `command` calls carry the Git repository of the
//! focused pane ([`Request::git`]). If its remote is on github.com, the plugin asks Patina for two
//! requests to https://api.github.com in one answer: the newest pull request of the branch and
//! the check runs of its last commit. Both go with the token (`[secret]`; Patina adds it from the
//! system keyring, the plugin never sees it). If no token is saved, the keyring is locked or
//! there is none, it asks once more without the token (a second round): public repositories
//! work without one. The `fetched` call carries no `git`, so the answer keeps the repository and
//! the branch in its `state`.
//!
//! The hint shows only what the plugin checked or counted itself: the repository path (letters,
//! digits and `._-`), the number of the pull request and fixed words. Nothing of a response body
//! (no titles, no messages) reaches the header.

use patina_plugin_sdk::{
    Call, Fetch, FetchResponse, Request, Response, MAX_STATE, MAX_STATUS_CHARS,
};
use serde::{Deserialize, Serialize};

/// The API's address.
const API: &str = "https://api.github.com";
/// The only server whose repositories this plugin knows (no GitHub Enterprise).
const GITHUB: &str = "github.com";
/// The command of the manifest.
const COMMAND: &str = "github-status";
/// The ids of the two requests.
const PR: &str = "pr";
const CI: &str = "ci";
/// How long a hint stays: a little longer than `status_interval`, so it lasts until the next one.
const SECS: u32 = 185;
/// The longest branch name the plugin asks for (encoded at most three times as long: well within
/// GitHub's and Patina's URL limits).
const MAX_BRANCH: usize = 200;
/// The longest owner or repository name GitHub allows.
const MAX_SEGMENT: usize = 100;

/// What the answer keeps for the `fetched` call.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    /// `owner/repo`.
    repo: String,
    /// The branch on GitHub.
    branch: String,
    /// Round 2: why the requests go without the token (`secret-missing`, `secret-locked` or
    /// `secret-unavailable`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry: Option<String>,
}

/// The fields of a pull request the plugin reads (GitHub sends many more).
#[derive(Deserialize)]
struct PullRequest {
    number: u64,
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    merged_at: Option<String>,
}

/// The check runs of a commit.
#[derive(Deserialize)]
struct CheckRuns {
    total_count: u64,
    #[serde(default)]
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
}

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Status => match target(request) {
            Some(state) => ask(&state),
            None => Response::empty(),
        },
        Call::Command(COMMAND) => match target(request) {
            Some(state) => ask(&state),
            // An error always reaches the user, also without the right `status`.
            None => Response::error(if request.german() {
                "Kein GitHub-Repository im aktiven Pane"
            } else {
                "No GitHub repository in the focused pane"
            }),
        },
        Call::Fetched("status" | "command") => fetched(request),
        // Every other call: nothing to do.
        _ => Response::empty(),
    }
}

/// The repository and branch of the focused pane, if it is a GitHub repository with a branch.
fn target(request: &Request) -> Option<State> {
    let git = request.git.as_ref()?;
    let remote = git.remote.as_ref()?;
    if remote.host != GITHUB {
        return None;
    }
    let branch = git.remote_branch()?;
    let mut segments = remote.path.split('/');
    let (Some(owner), Some(repo), None) = (segments.next(), segments.next(), segments.next())
    else {
        return None;
    };
    let fine = |name: &str| {
        !name.is_empty()
            && name.len() <= MAX_SEGMENT
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    (fine(owner) && fine(repo) && !branch.is_empty() && branch.len() <= MAX_BRANCH).then(|| State {
        repo: format!("{owner}/{repo}"),
        branch: branch.to_owned(),
        retry: None,
    })
}

/// The two requests, with the token unless this is the round without it.
fn ask(state: &State) -> Response {
    let owner = state.repo.split('/').next().unwrap_or_default();
    let branch = encode(&state.branch);
    let base = format!("{API}/repos/{}", state.repo);
    let requests = [
        (
            PR,
            format!("{base}/pulls?head={owner}:{branch}&state=all&per_page=1"),
        ),
        (
            CI,
            format!("{base}/commits/{branch}/check-runs?per_page=10"),
        ),
    ]
    .map(|(id, url)| {
        let fetch = Fetch::get(id, &url)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if state.retry.is_some() {
            fetch
        } else {
            fetch.secret()
        }
    });
    let kept = serde_json::to_string(state).unwrap_or_default();
    debug_assert!(kept.len() <= MAX_STATE);
    Response::fetch(requests.into(), Some(&kept))
}

/// Every byte outside `[A-Za-z0-9._~-]` percent-encoded (`feature/x` becomes `feature%2Fx`).
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The responses: one hint, or round 2 without the token.
fn fetched(request: &Request) -> Response {
    let Some(state) = request
        .state
        .as_deref()
        .and_then(|kept| serde_json::from_str::<State>(kept).ok())
    else {
        return Response::empty();
    };
    let (pr, ci) = (request.response(PR), request.response(CI));
    let without_token = [pr, ci].into_iter().flatten().find_map(|response| {
        response
            .error
            .as_deref()
            .filter(|error| error.starts_with("secret-"))
    });
    if let (Some(why), None) = (without_token, &state.retry) {
        // Round 1 only: round 2 never carries the token, so it never comes back here.
        return ask(&State {
            retry: Some(why.to_owned()),
            ..state
        });
    }
    let german = request.german();
    let tail = match problem(pr).or_else(|| problem(ci)) {
        Some(Problem::NotFound) if state.retry.as_deref() == Some("secret-locked") => {
            Problem::Locked.text(german).to_owned()
        }
        Some(problem) => problem.text(german).to_owned(),
        None => format!("{} · {}", pull_request(pr, german), checks(ci, german)),
    };
    Response::status(&fit(&state.repo, &tail), SECS)
}

/// What stops the plugin from showing the status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    TokenRefused,
    Denied,
    RateLimit,
    NotFound,
    Locked,
    Refused,
    Unavailable,
}

impl Problem {
    fn text(self, german: bool) -> &'static str {
        match (self, german) {
            (Problem::TokenRefused, false) => "token refused",
            (Problem::TokenRefused, true) => "Token abgelehnt",
            (Problem::Denied, false) => "access denied",
            (Problem::Denied, true) => "Zugriff verweigert",
            (Problem::RateLimit, false) => "GitHub rate limit reached (add a token)",
            (Problem::RateLimit, true) => "GitHub-Limit erreicht (Token eintragen)",
            (Problem::NotFound, false) => "repository not found (private? add a token)",
            (Problem::NotFound, true) => "Repository nicht gefunden (privat? Token eintragen)",
            (Problem::Locked, false) => "keyring locked",
            (Problem::Locked, true) => "Schlüsselbund gesperrt",
            (Problem::Refused, false) => "request refused (approve api.github.com)",
            (Problem::Refused, true) => "Anfrage abgelehnt (api.github.com freigeben)",
            (Problem::Unavailable, false) => "GitHub unavailable",
            (Problem::Unavailable, true) => "GitHub nicht erreichbar",
        }
    }
}

/// The problem a response shows, if any (other HTTP errors only make its part unknown).
fn problem(response: Option<&FetchResponse>) -> Option<Problem> {
    let Some(response) = response else {
        return Some(Problem::Unavailable);
    };
    if let Some(error) = response.error.as_deref() {
        return Some(match error {
            "refused" => Problem::Refused,
            _ => Problem::Unavailable,
        });
    }
    let rate_limit = || {
        response
            .body
            .as_deref()
            .is_some_and(|body| body.to_ascii_lowercase().contains("rate limit"))
    };
    match response.status? {
        401 => Some(Problem::TokenRefused),
        403 | 429 if rate_limit() => Some(Problem::RateLimit),
        403 => Some(Problem::Denied),
        404 => Some(Problem::NotFound),
        _ => None,
    }
}

/// The newest pull request of the branch: `PR #12 open`, … or `no PR`.
fn pull_request(response: Option<&FetchResponse>, german: bool) -> String {
    let newest = response
        .filter(|response| response.ok())
        .and_then(FetchResponse::json::<Vec<PullRequest>>)
        .map(|list| list.into_iter().next());
    let Some(newest) = newest else {
        return if german { "PR unbekannt" } else { "PR unknown" }.to_owned();
    };
    let Some(pr) = newest else {
        return if german { "kein PR" } else { "no PR" }.to_owned();
    };
    let state = match (pr.state.as_str(), pr.draft, pr.merged_at.is_some(), german) {
        (_, _, true, false) => "merged",
        (_, _, true, true) => "zusammengeführt",
        ("open", true, _, false) => "draft",
        ("open", true, _, true) => "Entwurf",
        ("open", false, _, false) => "open",
        ("open", false, _, true) => "offen",
        (_, _, _, false) => "closed",
        (_, _, _, true) => "geschlossen",
    };
    format!("PR #{} {state}", pr.number)
}

/// The CI status of the branch's last commit, from its first 10 check runs.
fn checks(response: Option<&FetchResponse>, german: bool) -> &'static str {
    let runs = response
        .filter(|response| response.ok())
        .and_then(FetchResponse::json::<CheckRuns>);
    let failed = |run: &CheckRun| {
        matches!(
            run.conclusion.as_deref(),
            Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure")
        )
    };
    let words = match runs {
        None => ("CI unknown", "CI unbekannt"),
        Some(runs) if runs.total_count == 0 || runs.check_runs.is_empty() => {
            ("no checks", "keine Checks")
        }
        Some(runs) if runs.check_runs.iter().any(failed) => ("CI failed", "CI fehlgeschlagen"),
        Some(runs) if runs.check_runs.iter().any(|run| run.status != "completed") => {
            ("CI running", "CI läuft")
        }
        Some(_) => ("CI passed", "CI erfolgreich"),
    };
    if german {
        words.1
    } else {
        words.0
    }
}

/// `repo · tail` in at most [`MAX_STATUS_CHARS`] characters: a long repository path is cut,
/// the status always stays whole.
fn fit(repo: &str, tail: &str) -> String {
    let room = MAX_STATUS_CHARS.saturating_sub(" · ".chars().count() + tail.chars().count());
    let repo = if repo.chars().count() <= room {
        repo.to_owned()
    } else {
        let cut: String = repo.chars().take(room.saturating_sub(1)).collect();
        format!("{cut}…")
    };
    format!("{repo} · {tail}")
}

patina_plugin_sdk::patina_plugin!(handle);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const GIT: &str = r#"{"branch":"feature/x","upstream":"feature/x",
        "remote":{"host":"github.com","path":"octo/patina"}}"#;

    fn call(call: &str, lang: &str, git: Option<&str>) -> Request {
        let git = git
            .map(|git| format!(r#","git":{git}"#))
            .unwrap_or_default();
        serde_json::from_str(&format!(
            r#"{{"api":2,"call":"{call}","command":"github-status","lang":"{lang}"{git}}}"#
        ))
        .unwrap()
    }

    fn state(retry: Option<&str>) -> String {
        serde_json::to_string(&State {
            repo: "octo/patina".into(),
            branch: "feature/x".into(),
            retry: retry.map(str::to_owned),
        })
        .unwrap()
    }

    /// A `fetched` call for `origin` with the two responses.
    fn fetched_for(origin: &str, lang: &str, kept: &str, pr: Value, ci: Value) -> Request {
        let request = json!({"api": 2, "call": "fetched", "for": origin, "lang": lang,
            "state": kept, "responses": [pr, ci]});
        serde_json::from_value(request).unwrap()
    }

    /// The hint for the two responses of a status call (round 1, English).
    fn hint(pr: Value, ci: Value) -> String {
        hint_in("en", pr, ci)
    }

    fn hint_in(lang: &str, pr: Value, ci: Value) -> String {
        let answer = handle(&fetched_for("status", lang, &state(None), pr, ci));
        let json = serde_json::to_value(&answer).unwrap();
        assert_eq!(json["actions"][0]["status"]["secs"], SECS, "{json}");
        json["actions"][0]["status"]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn ok(id: &str, body: Value) -> Value {
        json!({"id": id, "status": 200, "type": "application/json", "body": body.to_string()})
    }

    fn pr(body: Value) -> Value {
        ok(PR, body)
    }

    fn ci(runs: &[(&str, Option<&str>)]) -> Value {
        let runs: Vec<Value> = runs
            .iter()
            .map(|(status, conclusion)| json!({"status": status, "conclusion": conclusion}))
            .collect();
        ok(CI, json!({"total_count": runs.len(), "check_runs": runs}))
    }

    fn passed() -> Value {
        ci(&[("completed", Some("success"))])
    }

    fn open_pr() -> Value {
        pr(
            json!([{"number": 12, "state": "open", "draft": false, "merged_at": null,
            "title": "\u{1b}[31mignored"}]),
        )
    }

    #[test]
    fn a_status_call_asks_for_the_pull_request_and_the_checks() {
        let json = serde_json::to_value(handle(&call("status", "en", Some(GIT)))).unwrap();
        let headers = json!({"accept": "application/vnd.github+json",
            "x-github-api-version": "2022-11-28"});
        assert_eq!(
            json,
            json!({"fetch": [
                {"id": "pr", "method": "GET", "headers": headers, "secret": true,
                 "url": "https://api.github.com/repos/octo/patina/pulls?head=octo:feature%2Fx&state=all&per_page=1"},
                {"id": "ci", "method": "GET", "headers": headers, "secret": true,
                 "url": "https://api.github.com/repos/octo/patina/commits/feature%2Fx/check-runs?per_page=10"},
            ], "state": r#"{"repo":"octo/patina","branch":"feature/x"}"#})
        );
    }

    #[test]
    fn the_branch_on_github_is_the_upstream_and_odd_bytes_are_encoded() {
        let git = r#"{"branch":"local","upstream":"fix/ä #1&x","remote":{"host":"github.com","path":"o.k/r_e-po"}}"#;
        let json = serde_json::to_value(handle(&call("status", "en", Some(git)))).unwrap();
        assert_eq!(
            json["fetch"][1]["url"],
            "https://api.github.com/repos/o.k/r_e-po/commits/fix%2F%C3%A4%20%231%26x/check-runs?per_page=10"
        );
        let kept: State = serde_json::from_str(json["state"].as_str().unwrap()).unwrap();
        assert_eq!(kept.branch, "fix/ä #1&x");
        // Without an upstream: the local branch.
        let git = r#"{"branch":"main","remote":{"host":"github.com","path":"octo/patina"}}"#;
        let json = serde_json::to_value(handle(&call("status", "en", Some(git)))).unwrap();
        assert_eq!(
            json["fetch"][0]["url"],
            "https://api.github.com/repos/octo/patina/pulls?head=octo:main&state=all&per_page=1"
        );
    }

    #[test]
    fn without_a_github_repository_there_is_nothing_to_ask() {
        for git in [
            None,
            // A detached HEAD without upstream.
            Some(r#"{"remote":{"host":"github.com","path":"octo/patina"}}"#),
            // No remote, another server, odd paths.
            Some(r#"{"branch":"main"}"#),
            Some(r#"{"branch":"main","remote":{"host":"gitlab.com","path":"octo/patina"}}"#),
            Some(r#"{"branch":"main","remote":{"host":"github.example.com","path":"o/p"}}"#),
            Some(r#"{"branch":"main","remote":{"host":"github.com","path":"octo"}}"#),
            Some(r#"{"branch":"main","remote":{"host":"github.com","path":"a/b/c"}}"#),
            Some(r#"{"branch":"main","remote":{"host":"github.com","path":"a/b?x=1"}}"#),
            Some(r#"{"branch":"main","remote":{"host":"github.com","path":"/b"}}"#),
        ] {
            assert_eq!(
                handle(&call("status", "en", git)),
                Response::empty(),
                "{git:?}"
            );
            assert_eq!(
                handle(&call("command", "en", git)),
                Response::error("No GitHub repository in the focused pane"),
                "{git:?}"
            );
        }
        assert_eq!(
            handle(&call("command", "de", None)),
            Response::error("Kein GitHub-Repository im aktiven Pane")
        );
        let long = format!(
            r#"{{"branch":"{}","remote":{{"host":"github.com","path":"o/p"}}}}"#,
            "b".repeat(201)
        );
        assert_eq!(
            handle(&call("status", "en", Some(&long))),
            Response::empty()
        );
    }

    #[test]
    fn the_command_asks_the_same_and_shows_the_same() {
        assert_eq!(
            handle(&call("command", "en", Some(GIT))),
            handle(&call("status", "en", Some(GIT)))
        );
        let answer = handle(&fetched_for(
            "command",
            "en",
            &state(None),
            open_pr(),
            passed(),
        ));
        assert_eq!(
            answer,
            Response::status("octo/patina · PR #12 open · CI passed", SECS)
        );
        // Another command id: not this plugin's.
        let mut other = call("command", "en", Some(GIT));
        other.command = Some("other".into());
        assert_eq!(handle(&other), Response::empty());
    }

    #[test]
    fn without_a_token_it_asks_once_more_without_one() {
        for error in ["secret-missing", "secret-locked", "secret-unavailable"] {
            let failed = |id: &str| json!({"id": id, "error": error});
            let answer = handle(&fetched_for(
                "status",
                "en",
                &state(None),
                failed(PR),
                failed(CI),
            ));
            let json = serde_json::to_value(&answer).unwrap();
            let fetch = json["fetch"].as_array().unwrap();
            assert_eq!(fetch.len(), 2, "{json}");
            assert!(
                fetch.iter().all(|request| request.get("secret").is_none()),
                "{json}"
            );
            assert_eq!(
                fetch[0]["url"],
                "https://api.github.com/repos/octo/patina/pulls?head=octo:feature%2Fx&state=all&per_page=1"
            );
            assert_eq!(json["state"].as_str().unwrap(), state(Some(error)));
            // Round 2 never asks again, whatever comes back.
            let again = handle(&fetched_for(
                "status",
                "en",
                &state(Some(error)),
                failed(PR),
                failed(CI),
            ));
            assert!(again.fetch.is_empty(), "{again:?}");
            assert_eq!(
                again,
                Response::status("octo/patina · GitHub unavailable", SECS)
            );
            let public = handle(&fetched_for(
                "status",
                "en",
                &state(Some(error)),
                open_pr(),
                passed(),
            ));
            assert_eq!(
                public,
                Response::status("octo/patina · PR #12 open · CI passed", SECS)
            );
        }
        // A private repository behind a locked keyring: say that, not "add a token".
        let not_found = |id: &str| json!({"id": id, "status": 404, "body": "{}"});
        assert_eq!(
            handle(&fetched_for(
                "status",
                "en",
                &state(Some("secret-locked")),
                not_found(PR),
                not_found(CI)
            )),
            Response::status("octo/patina · keyring locked", SECS)
        );
    }

    #[test]
    fn the_pull_request_is_open_draft_merged_closed_or_none() {
        let one = |state: &str, draft: bool, merged: Option<&str>| {
            pr(json!([{"number": 7, "state": state, "draft": draft, "merged_at": merged}]))
        };
        for (response, en, de) in [
            (open_pr(), "PR #12 open", "PR #12 offen"),
            (one("open", true, None), "PR #7 draft", "PR #7 Entwurf"),
            (
                one("closed", false, Some("2026-12-01T10:00:00Z")),
                "PR #7 merged",
                "PR #7 zusammengeführt",
            ),
            (
                one("closed", false, None),
                "PR #7 closed",
                "PR #7 geschlossen",
            ),
            (pr(json!([])), "no PR", "kein PR"),
            (
                pr(json!({"unexpected": true})),
                "PR unknown",
                "PR unbekannt",
            ),
            (
                json!({"id": PR, "status": 500, "body": "[]"}),
                "PR unknown",
                "PR unbekannt",
            ),
        ] {
            assert_eq!(
                hint(response.clone(), passed()),
                format!("octo/patina · {en} · CI passed")
            );
            assert_eq!(
                hint_in("de", response, passed()),
                format!("octo/patina · {de} · CI erfolgreich")
            );
        }
    }

    #[test]
    fn the_checks_passed_failed_are_running_or_are_none() {
        for (response, en, de) in [
            (passed(), "CI passed", "CI erfolgreich"),
            (
                ci(&[
                    ("completed", Some("success")),
                    ("completed", Some("neutral")),
                    ("completed", Some("skipped")),
                ]),
                "CI passed",
                "CI erfolgreich",
            ),
            (
                ci(&[("in_progress", None), ("completed", Some("timed_out"))]),
                "CI failed",
                "CI fehlgeschlagen",
            ),
            (
                ci(&[("completed", Some("success")), ("queued", None)]),
                "CI running",
                "CI läuft",
            ),
            (ci(&[]), "no checks", "keine Checks"),
            (
                json!({"id": CI, "status": 422, "body": "{\"message\":\"No commit found\"}"}),
                "CI unknown",
                "CI unbekannt",
            ),
        ] {
            assert_eq!(
                hint(open_pr(), response.clone()),
                format!("octo/patina · PR #12 open · {en}")
            );
            assert_eq!(
                hint_in("de", open_pr(), response),
                format!("octo/patina · PR #12 offen · {de}")
            );
        }
        for conclusion in ["failure", "cancelled", "action_required", "startup_failure"] {
            assert_eq!(
                hint(open_pr(), ci(&[("completed", Some(conclusion))])),
                "octo/patina · PR #12 open · CI failed"
            );
        }
    }

    #[test]
    fn problems_get_a_short_text_and_never_the_body() {
        let both = |response: Value| {
            let mut pr = response.clone();
            pr["id"] = json!(PR);
            let mut ci = response;
            ci["id"] = json!(CI);
            (hint(pr.clone(), ci.clone()), hint_in("de", pr, ci))
        };
        let limit = r#"{"message":"API rate limit exceeded for 192.0.2.1. <b>evil</b>"}"#;
        for (response, en, de) in [
            (
                json!({"status": 401, "body": "{\"message\":\"Bad credentials\"}"}),
                "token refused",
                "Token abgelehnt",
            ),
            (
                json!({"status": 403, "body": limit}),
                "GitHub rate limit reached (add a token)",
                "GitHub-Limit erreicht (Token eintragen)",
            ),
            (
                json!({"status": 429, "body": "secondary rate limit"}),
                "GitHub rate limit reached (add a token)",
                "GitHub-Limit erreicht (Token eintragen)",
            ),
            (
                json!({"status": 403, "body": "{\"message\":\"Resource not accessible\"}"}),
                "access denied",
                "Zugriff verweigert",
            ),
            (
                json!({"status": 404, "body": "{\"message\":\"Not Found\"}"}),
                "repository not found (private? add a token)",
                "Repository nicht gefunden (privat? Token eintragen)",
            ),
            (
                json!({"error": "refused"}),
                "request refused (approve api.github.com)",
                "Anfrage abgelehnt (api.github.com freigeben)",
            ),
            (
                json!({"error": "timeout"}),
                "GitHub unavailable",
                "GitHub nicht erreichbar",
            ),
            (
                json!({"error": "connect"}),
                "GitHub unavailable",
                "GitHub nicht erreichbar",
            ),
            (
                json!({"error": "tls"}),
                "GitHub unavailable",
                "GitHub nicht erreichbar",
            ),
            (
                json!({"error": "too-large"}),
                "GitHub unavailable",
                "GitHub nicht erreichbar",
            ),
            (
                json!({"error": "rate-limited"}),
                "GitHub unavailable",
                "GitHub nicht erreichbar",
            ),
        ] {
            assert_eq!(
                both(response.clone()),
                (format!("octo/patina · {en}"), format!("octo/patina · {de}")),
                "{response}"
            );
        }
        // A problem of only one response is enough; a missing response too.
        assert_eq!(
            hint(open_pr(), json!({"id": CI, "error": "timeout"})),
            "octo/patina · GitHub unavailable"
        );
        assert_eq!(
            hint(
                open_pr(),
                json!({"id": "other", "status": 200, "body": "{}"})
            ),
            "octo/patina · GitHub unavailable"
        );
    }

    #[test]
    fn a_long_repository_path_is_cut_so_the_hint_fits() {
        let repo = format!("{}/{}", "o".repeat(39), "r".repeat(100));
        let kept = serde_json::to_string(&State {
            repo: repo.clone(),
            branch: "main".into(),
            retry: None,
        })
        .unwrap();
        for lang in ["en", "de"] {
            let not_found = |id: &str| json!({"id": id, "status": 404, "body": "{}"});
            for (pr, ci) in [(open_pr(), passed()), (not_found(PR), not_found(CI))] {
                let answer = handle(&fetched_for("status", lang, &kept, pr, ci));
                let json = serde_json::to_value(&answer).unwrap();
                let text = json["actions"][0]["status"]["text"].as_str().unwrap();
                assert_eq!(text.chars().count(), MAX_STATUS_CHARS, "{text}");
                assert!(text.starts_with("ooo") && text.contains("…"), "{text}");
            }
        }
        assert_eq!(
            fit("octo/patina", "no PR · no checks"),
            "octo/patina · no PR · no checks"
        );
    }

    #[test]
    fn other_calls_do_nothing() {
        for name in [
            "hosts",
            "snippets",
            "refresh",
            "rules",
            "rule_event",
            "something-new",
        ] {
            assert_eq!(
                handle(&call(name, "en", Some(GIT))),
                Response::empty(),
                "{name}"
            );
        }
        // A `fetched` call of a refresh, or without its state.
        assert_eq!(
            handle(&fetched_for(
                "refresh",
                "en",
                &state(None),
                open_pr(),
                passed()
            )),
            Response::empty()
        );
        assert_eq!(
            handle(&fetched_for("status", "en", "garbage", open_pr(), passed())),
            Response::empty()
        );
    }
}
