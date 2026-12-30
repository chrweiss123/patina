// SPDX-License-Identifier: GPL-3.0-or-later
//! The one door every AI request passes before anything touches the network.
//!
//! [`check_and_prepare`] is the only maker of an [`Approved`] request, and the client
//! (`ai::client::execute`) takes nothing else: no request can reach a provider without passing
//! here. Today it enforces the system policy (`[ai] enabled`), the master switch and the
//! approved targets (the provider must be in the settings, approved for its URL as it is now,
//! and that URL must be HTTPS or plain HTTP to this computer), keeps embeddings (the semantic
//! search) on an Ollama server on this computer, and logs that a request passed.
//!
//! The classification rules (`levels.rs`) are enforced here too, and nowhere else: the policy's
//! list of providers, the levels (a chat whose data is classified above the provider's level is
//! refused; [`Request::level`] comes back as the level that counted) and redaction (every text
//! of the request rewritten before it leaves, [`Approved::redacted`] counts the places).

use super::client::{ChatMessage, Role};
use super::levels::Rules;
use super::provider::{check_url, is_loopback, Config, Endpoint, Kind, Provider, UrlError};

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A chat: the messages go to the provider, its answer comes back.
    Chat,
    /// The list of the provider's models (nothing of the user's is sent).
    Models,
    /// Documentation (a runbook or a wiki article) written from command blocks the user chose
    /// (see `docs_app.rs`); sent and answered like a chat.
    Docs,
    /// A step of the AI agent (`ai/agent/`): the task, excerpts of the chosen folder's
    /// files and the output of commands the user approved.
    Agent,
    /// Embeddings for the semantic search: the texts go to the provider, vectors come back.
    /// Only to an Ollama server on this computer (see [`check_and_prepare`]).
    Embed,
}

impl Purpose {
    /// The word in the request log.
    pub fn id(self) -> &'static str {
        match self {
            Purpose::Chat => "chat",
            Purpose::Models => "models",
            Purpose::Docs => "docs",
            Purpose::Agent => "agent",
            Purpose::Embed => "embed",
        }
    }
}

/// A request before the gate.
#[derive(Clone, Debug)]
pub struct Request {
    /// The provider as the caller knows it; the gate checks it against the settings.
    pub provider: Provider,
    pub purpose: Purpose,
    /// What is sent (empty for [`Purpose::Models`]).
    pub messages: Vec<ChatMessage>,
    /// The classification level of what is sent, as the caller worked it out (a level name;
    /// `None`: unclassified, which counts as the highest level while levels are on). After the
    /// gate: the level that counted, `None` while levels are off (the log shows "-").
    pub level: Option<String>,
}

impl Request {
    /// A chat with `messages` for `provider`.
    pub fn chat(provider: Provider, messages: Vec<ChatMessage>) -> Request {
        Request {
            provider,
            purpose: Purpose::Chat,
            messages,
            level: None,
        }
    }

    /// The embeddings of `texts` (one user message each) from `provider`.
    pub fn embed(provider: Provider, texts: Vec<String>) -> Request {
        Request {
            provider,
            purpose: Purpose::Embed,
            messages: texts
                .into_iter()
                .map(|content| ChatMessage {
                    role: Role::User,
                    content,
                })
                .collect(),
            level: None,
        }
    }

    /// The model list of `provider`.
    pub fn models(provider: Provider) -> Request {
        Request {
            provider,
            purpose: Purpose::Models,
            messages: Vec::new(),
            level: None,
        }
    }
}

/// A request that passed the gate (only [`check_and_prepare`] makes one).
#[derive(Clone, Debug)]
pub struct Approved {
    request: Request,
    endpoint: Endpoint,
    redacted: usize,
}

impl Approved {
    pub fn request(&self) -> &Request {
        &self.request
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// How many places redaction replaced in the request (0 while it is off).
    pub fn redacted(&self) -> usize {
        self.redacted
    }
}

/// What the gate knows: the policy and the settings as they are now.
#[derive(Clone, Debug)]
pub struct Context<'a> {
    /// The system policy allows the assistant (`policy::current().ai_allowed()`).
    pub policy_allows: bool,
    /// The system policy allows agent mode (`policy::current().ai_agent_allowed()`).
    pub agent_allowed: bool,
    pub config: &'a Config,
    /// Levels, the policy's providers and redaction (`Rules::default()`: none of them).
    pub rules: Rules,
}

/// Why the gate kept a request back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The system policy does not allow the assistant.
    Policy,
    /// The system policy does not allow agent mode.
    AgentPolicy,
    /// The master switch is off.
    Off,
    /// No provider with this id in the settings.
    UnknownProvider,
    /// The provider is not approved for its URL (or the caller's copy is outdated).
    NotApproved,
    /// The URL is not one requests may go to.
    Url(UrlError),
    /// The system policy does not list this provider (`[ai] providers`).
    ProviderNotAllowed,
    /// The data is classified above the provider's level (both level names).
    Level { data: String, provider: String },
    /// Embeddings only go to an Ollama server on this computer.
    NotLocal,
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::Policy => {
                crate::modules::ai::t("the-system-policy-does-not-allow-the-ai").to_owned()
            }
            Refused::AgentPolicy => {
                crate::modules::ai::t("the-system-policy-does-not-allow-the-ai-agent").to_owned()
            }
            Refused::Off => {
                crate::modules::ai::t("the-ai-assistant-is-switched-off-settings-ai").to_owned()
            }
            Refused::UnknownProvider => {
                crate::modules::ai::t("this-ai-provider-is-no-longer-in-the-settings").to_owned()
            }
            Refused::NotApproved => {
                crate::modules::ai::t("this-ai-provider-is-not-approved-approve-it").to_owned()
            }
            Refused::Url(error) => {
                crate::modules::ai::ta("not-sent-reason", &[("reason", error.message())])
            }
            Refused::ProviderNotAllowed => {
                crate::modules::ai::t("the-system-policy-does-not-allow-this-ai").to_owned()
            }
            Refused::Level { data, provider } => crate::modules::ai::ta(
                "not-sent-the-data-is-classified-data-this",
                &[("data", data), ("provider", provider)],
            ),
            Refused::NotLocal => {
                crate::modules::ai::t("the-semantic-search-only-uses-an-ollama").to_owned()
            }
        }
    }
}

/// The level `request` counts as while levels are on (`None`: levels are off, or the request
/// sends nothing of the user's): what the request log shows, refused or not.
pub fn level_of(context: &Context<'_>, request: &Request) -> Option<String> {
    let rules = &context.rules;
    // Everything but the model list sends the user's data.
    (rules.on() && request.purpose != Purpose::Models)
        .then(|| rules.name(rules.data_rank(request.level.as_deref())))
}

/// The gate: the request as it may go out, or why it may not. Called on the UI thread, before
/// the work goes to a background thread.
pub fn check_and_prepare(context: &Context<'_>, request: Request) -> Result<Approved, Refused> {
    if !context.policy_allows {
        return Err(Refused::Policy);
    }
    if request.purpose == Purpose::Agent && !context.agent_allowed {
        return Err(Refused::AgentPolicy);
    }
    if !context.config.enabled {
        return Err(Refused::Off);
    }
    let Some(current) = context.config.provider(&request.provider.id) else {
        return Err(Refused::UnknownProvider);
    };
    if current.url != request.provider.url || current.kind != request.provider.kind {
        return Err(Refused::NotApproved);
    }
    let endpoint = check_url(&current.url).map_err(Refused::Url)?;
    if !current.is_approved() {
        return Err(Refused::NotApproved);
    }
    // The texts of the search index (history, evidence logs, case files) never leave this
    // computer.
    if request.purpose == Purpose::Embed
        && (current.kind != Kind::Ollama || !is_loopback(&endpoint.host))
    {
        return Err(Refused::NotLocal);
    }
    let rules = &context.rules;
    if !rules.provider_allowed(
        &endpoint.host,
        super::levels::port_of(&endpoint.base, endpoint.secure),
    ) {
        return Err(Refused::ProviderNotAllowed);
    }
    let mut request = request;
    request.level = level_of(context, &request);
    if let Some(data) = &request.level {
        let provider = rules.provider_rank(&current.id);
        if provider < rules.data_rank(Some(data)) {
            return Err(Refused::Level {
                data: data.clone(),
                provider: rules.name(provider),
            });
        }
    }
    let mut redacted = 0;
    if let Some(options) = &rules.redact {
        // One redactor for the whole request: the same value keeps its number in every message.
        let mut redactor = crate::modules::case::evidence::redact::Redactor::new(options.clone());
        for message in &mut request.messages {
            message.content = redactor.text(&message.content);
        }
        redacted = redactor.counts().values().sum();
    }
    // The values of the unlocked vault never leave, redaction on or off (`secrets::mask`).
    for message in &mut request.messages {
        redacted += crate::modules::secrets::vault::mask::redact_in_place(&mut message.content);
    }
    // Never the messages: only that a request passed, and where to.
    log::info!(
        "AI request ({}) to an approved provider passed the gate ({} bytes of messages)",
        request.purpose.id(),
        request
            .messages
            .iter()
            .map(|message| message.content.len())
            .sum::<usize>()
    );
    Ok(Approved {
        request,
        endpoint,
        redacted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(url: &str, approved: Option<&str>) -> Config {
        Config {
            enabled: true,
            providers: vec![Provider {
                id: "p1".into(),
                name: "Here".into(),
                kind: Kind::Ollama,
                url: url.into(),
                model: "m".into(),
                approved: approved.map(str::to_owned),
            }],
        }
    }

    fn ask(config: &Config, policy_allows: bool) -> Result<Approved, Refused> {
        let context = Context {
            policy_allows,
            agent_allowed: true,
            config,
            rules: Rules::default(),
        };
        let provider = config.providers[0].clone();
        check_and_prepare(&context, Request::chat(provider, Vec::new()))
    }

    #[test]
    fn only_approved_providers_of_an_enabled_assistant_pass() {
        let url = "http://127.0.0.1:11434";
        let approved = config(url, Some(url));
        let passed = ask(&approved, true).expect("approved");
        assert_eq!(passed.endpoint().base, url);
        assert_eq!(passed.request().level, None);
        assert_eq!(ask(&approved, false).unwrap_err(), Refused::Policy);
        let mut off = approved.clone();
        off.enabled = false;
        assert_eq!(ask(&off, true).unwrap_err(), Refused::Off);
        assert_eq!(
            ask(&config(url, None), true).unwrap_err(),
            Refused::NotApproved
        );
        assert_eq!(
            ask(&config(url, Some("http://127.0.0.1:1")), true).unwrap_err(),
            Refused::NotApproved
        );
        let plain = "http://example.org";
        assert_eq!(
            ask(&config(plain, Some(plain)), true).unwrap_err(),
            Refused::Url(UrlError::PlainHttp)
        );
        // A copy of the provider with another URL than the settings have is not trusted.
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &approved,
            rules: Rules::default(),
        };
        let mut stale = approved.providers[0].clone();
        stale.url = "http://localhost:9".into();
        stale.approved = Some(stale.url.clone());
        assert_eq!(
            check_and_prepare(&context, Request::models(stale.clone())).unwrap_err(),
            Refused::NotApproved
        );
        // Agent steps need the policy's agent mode as well; other requests do not.
        let no_agent = Context {
            agent_allowed: false,
            rules: Rules::default(),
            ..context
        };
        let mut agent = Request::chat(approved.providers[0].clone(), Vec::new());
        agent.purpose = Purpose::Agent;
        assert_eq!(
            check_and_prepare(&no_agent, agent.clone()).unwrap_err(),
            Refused::AgentPolicy
        );
        assert!(check_and_prepare(&context, agent).is_ok());
        assert!(check_and_prepare(
            &no_agent,
            Request::chat(approved.providers[0].clone(), Vec::new())
        )
        .is_ok());
        stale.id = "p9".into();
        assert_eq!(
            check_and_prepare(&context, Request::models(stale)).unwrap_err(),
            Refused::UnknownProvider
        );
    }

    /// A context with levels on: provider p1 of level `provider` (`None`: none).
    fn levelled<'a>(config: &'a Config, provider: Option<&str>) -> Context<'a> {
        use crate::modules::ai::levels::{Kind, Settings};
        let mut settings = Settings {
            on: true,
            ..Settings::default()
        };
        settings.set(Kind::Provider, "p1", provider);
        Context {
            policy_allows: true,
            agent_allowed: true,
            config,
            rules: Rules::new(&settings, &crate::policy::AiPolicy::unrestricted()),
        }
    }

    fn chat_of(config: &Config, level: Option<&str>) -> Request {
        Request {
            level: level.map(str::to_owned),
            ..Request::chat(
                config.providers[0].clone(),
                vec![ChatMessage {
                    role: super::super::client::Role::User,
                    content: "mail ops@example.org from 10.1.2.3".into(),
                }],
            )
        }
    }

    #[test]
    fn secrets_are_masked_by_default_and_nothing_else() {
        use crate::modules::ai::levels::Settings;
        let url = "http://127.0.0.1:11434";
        let config = config(url, Some(url));
        let context = |settings: &Settings| Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::new(settings, &crate::policy::AiPolicy::unrestricted()),
        };
        let text = "mail ops@example.org from 10.1.2.3 with password=hunter2-secret";
        let request = Request::chat(
            config.providers[0].clone(),
            vec![ChatMessage {
                role: super::super::client::Role::User,
                content: text.into(),
            }],
        );
        let sent = check_and_prepare(&context(&Settings::default()), request.clone()).unwrap();
        let content = &sent.request().messages[0].content;
        assert!(!content.contains("hunter2"), "{content}");
        assert!(content.contains("ops@example.org") && content.contains("10.1.2.3"));
        assert_eq!(sent.redacted(), 1);
        // The user can switch it off.
        let off = Settings {
            redact: false,
            ..Settings::default()
        };
        let sent = check_and_prepare(&context(&off), request).unwrap();
        assert_eq!(sent.request().messages[0].content, text);
    }

    #[test]
    fn values_of_the_unlocked_vault_never_leave_also_with_redaction_off() {
        use crate::modules::ai::levels::Settings;
        let url = "http://127.0.0.1:11434";
        let config = config(url, Some(url));
        let off = Settings {
            redact: false,
            ..Settings::default()
        };
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::new(&off, &crate::policy::AiPolicy::unrestricted()),
        };
        let request = Request::chat(
            config.providers[0].clone(),
            vec![ChatMessage {
                role: super::super::client::Role::User,
                content: "the db password is Qu1nce-Tart, the PIN 123".into(),
            }],
        );
        crate::modules::secrets::vault::mask::tests::publish_values(&["Qu1nce-Tart", "123"]);
        let sent = check_and_prepare(&context, request.clone()).unwrap();
        crate::modules::secrets::vault::mask::publish(None);
        assert_eq!(
            sent.request().messages[0].content,
            "the db password is [SECRET], the PIN 123"
        );
        assert_eq!(sent.redacted(), 1);
        // Locked: nothing to replace.
        let sent = check_and_prepare(&context, request).unwrap();
        assert!(sent.request().messages[0].content.contains("Qu1nce-Tart"));
    }

    #[test]
    fn data_never_goes_to_a_provider_with_too_low_a_level() {
        let url = "http://127.0.0.1:11434";
        let config = config(url, Some(url));
        let refused = |data: &str, provider: &str| Refused::Level {
            data: data.into(),
            provider: provider.into(),
        };
        // Every pair of levels: through only when the provider's is at least the data's.
        let names = crate::modules::ai::levels::DEFAULT_NAMES;
        for (p, provider) in names.iter().enumerate() {
            let context = levelled(&config, Some(provider));
            for (d, data) in names.iter().enumerate() {
                let result = check_and_prepare(&context, chat_of(&config, Some(data)));
                if p >= d {
                    assert_eq!(result.unwrap().request().level.as_deref(), Some(*data));
                } else {
                    assert_eq!(result.unwrap_err(), refused(data, provider));
                }
            }
            // Unclassified data counts as the highest level.
            let unclassified = check_and_prepare(&context, chat_of(&config, None));
            assert_eq!(unclassified.is_ok(), *provider == "secret", "{provider}");
        }
        // Documentation, agent steps and embeddings carry data too: the same rule.
        let low = levelled(&config, Some("internal"));
        for purpose in [Purpose::Docs, Purpose::Agent] {
            let mut request = chat_of(&config, Some("secret"));
            request.purpose = purpose;
            assert_eq!(
                check_and_prepare(&low, request).unwrap_err(),
                refused("secret", "internal"),
                "{purpose:?}"
            );
        }
        let embed = Request::embed(config.providers[0].clone(), vec!["ls".into()]);
        assert_eq!(
            check_and_prepare(&low, embed).unwrap_err(),
            refused("secret", "internal")
        );
        // A provider without a level gets only the lowest level's data.
        let context = levelled(&config, None);
        assert!(check_and_prepare(&context, chat_of(&config, Some("public"))).is_ok());
        assert_eq!(
            check_and_prepare(&context, chat_of(&config, Some("internal"))).unwrap_err(),
            refused("internal", "public")
        );
        assert_eq!(
            level_of(&context, &chat_of(&config, None)).as_deref(),
            Some("secret")
        );
        // The model list sends nothing of the user's: no level counts.
        let models = Request::models(config.providers[0].clone());
        assert_eq!(level_of(&context, &models), None);
        assert!(check_and_prepare(&context, models).is_ok());
        // Levels off: no level at all, whatever the request says.
        let off = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::default(),
        };
        let passed = check_and_prepare(&off, chat_of(&config, Some("secret"))).unwrap();
        assert_eq!(passed.request().level, None);
        assert_eq!(passed.redacted(), 0);
    }

    #[test]
    fn the_policy_list_and_redaction_apply_to_every_request() {
        let url = "http://127.0.0.1:11434";
        let config = config(url, Some(url));
        let mut policy = crate::policy::AiPolicy::unrestricted();
        policy.redact = Some(true);
        crate::policy::set_policy_for_test(crate::policy::Policy::rules(
            "only = [\"ai.chat=127.0.0.1:11434\"]",
        ));
        let every_category = crate::modules::ai::levels::Settings {
            categories: crate::modules::case::evidence::redact::Category::ALL.to_vec(),
            ..crate::modules::ai::levels::Settings::default()
        };
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::new(&every_category, &policy),
        };
        let passed = check_and_prepare(&context, chat_of(&config, None)).unwrap();
        let sent = &passed.request().messages[0].content;
        assert!(
            !sent.contains("10.1.2.3") && !sent.contains("ops@example.org"),
            "{sent}"
        );
        assert!(
            sent.contains("[IP-1]") && sent.contains("[EMAIL-1]"),
            "{sent}"
        );
        assert_eq!(passed.redacted(), 2);
        crate::policy::set_policy_for_test(crate::policy::Policy::rules(
            "only = [\"ai.chat=ai.example.org:443\"]",
        ));
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::new(&crate::modules::ai::levels::Settings::default(), &policy),
        };
        for request in [
            chat_of(&config, None),
            Request::models(config.providers[0].clone()),
        ] {
            assert_eq!(
                check_and_prepare(&context, request).unwrap_err(),
                Refused::ProviderNotAllowed
            );
        }
    }

    #[test]
    fn a_private_key_whose_start_was_cut_off_is_redacted_too() {
        let url = "http://127.0.0.1:11434";
        let config = config(url, Some(url));
        let mut policy = crate::policy::AiPolicy::unrestricted();
        policy.redact = Some(true);
        let context = Context {
            policy_allows: true,
            agent_allowed: true,
            config: &config,
            rules: Rules::new(&crate::modules::ai::levels::Settings::default(), &policy),
        };
        // The end of a large file (the agent sends its start and end), or the last lines of a
        // pane: the key's first lines are not in the text.
        let body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW";
        let content = format!(
            "--- id (20000 bytes, start and end only) ---\nhead\n[...]\n{body}\n{body}\n\
             -----END OPENSSH PRIVATE KEY-----\nafter the key"
        );
        let request = Request::chat(
            config.providers[0].clone(),
            vec![ChatMessage {
                role: Role::User,
                content,
            }],
        );
        let passed = check_and_prepare(&context, request).unwrap();
        let sent = &passed.request().messages[0].content;
        assert!(!sent.contains(body), "{sent}");
        assert!(
            sent.contains("[...]") && sent.contains("after the key"),
            "{sent}"
        );
    }

    #[test]
    fn embeddings_only_go_to_an_ollama_server_on_this_computer() {
        let embed = |config: &Config| {
            let context = Context {
                policy_allows: true,
                agent_allowed: true,
                config,
                rules: Rules::default(),
            };
            let request = Request::embed(config.providers[0].clone(), vec!["ls".into()]);
            check_and_prepare(&context, request).map(|approved| approved.request().purpose)
        };
        let local = "http://localhost:11434";
        assert_eq!(embed(&config(local, Some(local))), Ok(Purpose::Embed));
        let remote = "https://ollama.example.org";
        assert_eq!(embed(&config(remote, Some(remote))), Err(Refused::NotLocal));
        let mut openai = config(local, Some(local));
        openai.providers[0].kind = Kind::OpenAi;
        assert_eq!(embed(&openai), Err(Refused::NotLocal));
        // Chats may still go to the approved remote server.
        let remote_config = config(remote, Some(remote));
        assert!(ask(&remote_config, true).is_ok());
    }
}
