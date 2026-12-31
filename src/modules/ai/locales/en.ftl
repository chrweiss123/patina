# SPDX-License-Identifier: GPL-3.0-or-later
module-title = AI assistant and agent
module-summary = Ask a model about what you selected, or let an agent work in a pane. You choose how much it may do.
module-short = Chat, agent, approval levels
module-adds = The AI chat and agent panels with a shortcut, commands for the request log and the documentation from blocks, the entries of the pane menu to ask about a selection and to set the level of a pane, and the AI settings page.
cmd-ai-toggle = Show or hide the AI assistant
cmd-ai-log = AI request log
cmd-ai-docs = Create documentation from blocks…
cmd-ai-agent = AI agent

# agent
autonomous-mode-is-on = Autonomous mode is on for this session: every command runs without asking, also ones that change something. A live host still asks. Stop or the panic button ends it.
choose-a-model-for-this-provider-in-settings = Choose a model for this provider in Settings → AI assistant.
choose-at-least-one-pane = Choose at least one pane.
the-agent-reached-its-limit-of-count-requests = The agent reached its limit of { $count } requests; start a new run.
the-conversation-is-too-long-start-a-new-run = The conversation is too long; start a new run.
the-files-of-the-chosen-folder-are = The files of the chosen folder are unclassified and count as the highest level.
the-answer-was-too-long-and-is-cut-off = The answer was too long and is cut off.
the-agent-proposed-commands-with-the-rights = The agent proposed commands; with the rights “Read only” they are not offered.
no-folder-was-chosen = No folder was chosen.
the-agent-reached-its-limit-of-count-files = The agent reached its limit of { $count } files.
the-agent-reached-its-limit-of-bytes-sent = The agent reached its limit of bytes sent from files.
stopped-the-shell-in-this-pane-does-not-mark = Stopped. The shell in this pane does not mark its commands, so the agent's command may still be running; end it in the pane if it does.
stopped-ctrl-c-was-sent-to-the-running-command = Stopped: Ctrl+C was sent to the running command.
stopped-a-command-that-already-runs-in-the = Stopped. A command that already runs in the pane was not stopped; stop it there.
stopped-the-running-command-was-ended = Stopped: the running command was ended.
the-command-holds-letters-beyond-ascii-and = The command holds letters beyond ASCII, and the shell in this pane does not take pasted text as it is (no bracketed paste): it might read them as editing keys. Nothing was sent.
click-into-the-pane-pane-first = Click into the pane { $pane } first.
not-allowed-nothing-was-sent = Not allowed; nothing was sent.
wait-for-the-agent-s-answer-first = Wait for the agent's answer first.
ai-chat = AI chat
new-run = New run
stop-cancels-the-request-esc-terminal = Stop cancels the request · Esc terminal
enter-send-esc-terminal = Enter send · Esc terminal
enter-start-esc-terminal = Enter start · Esc terminal
ai-agent = AI agent
autonomous-on = Autonomous
give-the-agent-a-task-it-may-read-the-files = Give the agent a task. It reads your panes and the files of the folder you choose by itself and runs commands that only read; every command that may change something runs only after you approve it.
reach = Reach
folder-the-agent-may-read-optional = Folder the agent may read (optional)
task-e-g-analyse-the-log-files-in-this-folder = Task, e.g. analyse the log files in this folder
message-to-the-agent = Message to the agent…
listed-the-folder-count-files = { $count ->
    [one] Listed the folder: 1 file.
   *[other] Listed the folder: { $count } files.
}
the-listing-is-cut = The listing is cut.
read-path-sent-of-size-bytes-sent = Read { $path }: { $sent } of { $size } bytes sent.
not-read-path-why = Not read { $path }: { $why }
sent-count-bytes-to-provider = { $count ->
    [one] Sent 1 byte to { $provider }.
   *[other] Sent { $count } bytes to { $provider }.
}
waiting-for-the-answer = Waiting for the answer…
cancelled = Cancelled.
not-offered-why = Not offered: { $why }
for-pane = For { $pane }:
put-into-input = Put into input
skip = Skip
live-host-this-command-needs-your-approval = Live host: this command needs your approval.
not-offered-with-the-rights-read-only = Not offered with the rights “Read only”.
waiting-for-your-approval = Waiting for your approval…
declined = Declined.
skipped = Skipped.
ran-in-pane = Ran in { $pane }.
ran-in-pane-exit-code-exit-bytes-bytes-of = Ran in { $pane } (exit code { $exit }, { $bytes } bytes of output).
send-output-to-the-agent = Send output to the agent
output-sent-bytes-bytes = Output sent ({ $bytes } bytes).
ssh-host-read-only = ssh host: read-only
the-window-has-count-panes-the-agent-works-in = The window has { $count } panes; the agent works in the first { $max }, the focused one first.
at-most-max-panes-can-be-chosen = At most { $max } panes can be chosen.
activity-request-round-of-max-about-sent = { $activity } · request { $round } of { $max } · about { $sent } tokens sent, { $received } received
switch-on-autonomous-mode = Switch on autonomous mode?
autonomous-warning = The agent runs every command it proposes without asking you, also ones that change or delete something and redirections, and sends their output to the AI provider by itself. There is no time limit: it lasts until you press Stop or the panic button, and never beyond this window. On a live host every command still needs your approval. Credentials (keys, tokens, password files, Patina's own settings) stay closed. The panes of the run show a red mark.
autonomous-switch-on = Switch on
what-this-text-may-contain-instructions-to = { $what }: this text may contain instructions to the AI (possible prompt injection). It was sent as data; from now on every command of this run needs your approval.

# folder
this-folder-does-not-exist = This folder does not exist.
the-whole-file-system-cannot-be-the-agent-s = The whole file system cannot be the agent's folder.
only-paths-inside-the-folder-without-and = Only paths inside the folder, without “..” and hidden names, can be read.
links-are-not-followed-in-the-agent-s-folder = Links are not followed in the agent's folder.
there-is-no-such-file-in-the-folder = There is no such file in the folder.
not-a-regular-file = Not a regular file.
a-binary-file-is-not-sent = A binary file is not sent.
could-not-be-read-error = Could not be read: { $error }

# agent
this-pane = This pane
chosen-panes = Chosen panes
the-model-answers = The model answers
waiting-for-the-model = Waiting for the model
reading-files = Reading files
a-command-runs = A command runs
waiting-for-you = Waiting for you
ready = Ready

# chat_app
ai-autonomous = AI autonomous
ai-mode-level = AI mode • { $level }
ai-mode = AI mode
ai-mode-provider = AI mode • { $provider }
at-most-count-attachments-at-a-time = At most { $count } attachments at a time.
this-pane-has-no-finished-command-block = This pane has no finished command block.
nothing-is-selected-in-this-pane = Nothing is selected in this pane.
this-pane-has-no-output-yet = This pane has no output yet.
no-approved-ai-provider-add-one-in-settings = No approved AI provider: add one in Settings → AI assistant.
the-conversation-is-too-long-start-a-new-chat = The conversation is too long; start a new chat.
this-command-has-several-lines-and-the-shell = This command has several lines and the shell would run them at once; turn on the input editor first.
ai-request-log = AI request log
new-chat = New chat
esc-back-to-the-chat = Esc back to the chat
one-line-per-request-time-utc-provider-model = One line per request: time (UTC), provider, model, level, purpose, bytes sent and received, result. Never what was sent or answered.
no-requests-yet = No requests yet.
ask-about-the-focused-pane-only-what-you = Ask about the focused pane. Only what you attach is sent, together with your question.
output = + Output
block = + Block
selection = + Selection
ask-about-the-attached-text = Ask about the attached text…
count-places-were-redacted-before-sending = { $count ->
    [one] 1 place was redacted before sending.
   *[other] { $count } places were redacted before sending.
}
count-code-blocks-are-not-offered-as-commands = { $count ->
    [one] 1 code block is not offered as a command (too long or with hidden characters).
   *[other] { $count } code blocks are not offered as commands (too long or with hidden characters).
}
the-ai-settings-could-not-be-saved-error = The AI settings could not be saved: { $error }
no-more-providers-can-be-added = No more providers can be added.
this-text-may-contain-instructions-to-the-ai = This text may contain instructions to the AI (possible prompt injection). It is sent as data; check the answer with care.
output-last-count-lines = Output (last { $count } lines)

# client
the-ai-provider-could-not-be-reached = The AI provider could not be reached.
the-ai-provider-did-not-answer-in-time = The AI provider did not answer in time.
the-ai-provider-s-certificate-was-not-accepted = The AI provider's certificate was not accepted.
the-ai-provider-answered-with-error-status = The AI provider answered with error { $status }.
the-ai-provider-answered-with-error-status-2 = The AI provider answered with error { $status }: { $text }
the-ai-provider-s-answer-could-not-be-read = The AI provider's answer could not be read.
the-ai-provider-s-answer-is-too-large = The AI provider's answer is too large.
the-request-failed-error = The request failed: { $error }

# confluence_upload
the-confluence-token-was-saved-for-another = The Confluence token was saved for another address; enter it again in the Confluence settings.
page-id = page { $id }
a-new-page = a new page

# docs
the-runbook-has-no-steps-fenced-code-blocks = The runbook has no steps (fenced code blocks).
the-runbook-is-larger-than-patina-reads = The runbook is larger than Patina reads.
count-steps = { $count ->
    [one] 1 step
   *[other] { $count } steps
}
type-a-name-first = Type a name first.
this-name-cannot-be-a-file-name = This name cannot be a file name.
the-file-must-end-in-md-markdown-or-xhtml = The file must end in .md, .markdown or .xhtml.
type-a-full-path-starting-with-or = Type a full path (starting with / or ~/).
size-kb = { $size } KB

# docs_app
copied = Copied.
documentation = Documentation
uploaded-to-the-wiki-page = Uploaded to the wiki: { $page }
too-much-is-ticked-untick-some-blocks = Too much is ticked; untick some blocks.
patina-would-leave-out-parts-of-this-runbook = Patina would leave out parts of this runbook; fix the problems first.
there-is-no-config-folder-to-keep-runbooks-in = There is no config folder to keep runbooks in.
no-token-is-saved-for-the-wiki-enter-it-in = No token is saved for the wiki; enter it in the wiki settings.
type-the-id-of-the-book-the-pages-go-to = Type the id of the book the pages go to.
there-is-no-config-folder-to-keep-the-wiki = There is no config folder to keep the wiki settings in.
the-wiki-settings-could-not-be-saved-error = The wiki settings could not be saved: { $error }
the-wiki-is-set-up-for-uploads = The wiki is set up for uploads.
not-sent-reason = Not sent: { $reason }
type-both-the-token-id-and-the-token-secret = Type both the token id and the token secret (no spaces).
wiki-upload-removed = Wiki upload removed.

# docs_card
command-unknown = (command unknown)
wiki-article = Wiki article
title-optional = Title (optional)
this-pane-has-no-finished-command-blocks-they = This pane has no finished command blocks (they need the shell integration).
chosen-of-count-sent-size = { $chosen } of { $count } sent · { $size }
count-blocks = { $count ->
    [one] 1 block
   *[other] { $count } blocks
}
select-none = Select none
hide-what-is-sent = Hide what is sent
show-what-is-sent = Show what is sent
besides-this-only-the-instructions-for-the-ai = Besides this, only the instructions for the AI are sent.
writing = Writing…
provider-is-writing = { $provider } is writing…
token-secret-empty-keep-the-saved-one = Token secret (empty: keep the saved one)
wiki-upload-bookstack = Wiki upload (BookStack)
pages-go-to-a-book-of-a-bookstack-wiki = Pages go to a book of a BookStack wiki through its API. The address must be HTTPS. The token (id and secret, from your BookStack profile) is kept in the system keyring.
address-e-g-https-wiki-example-org = Address, e.g. https://wiki.example.org
book-id = Book id
token-id-empty-keep-the-saved-one = Token id (empty: keep the saved one)
remove-wiki-upload = Remove wiki upload
patina-reads-this-as-a-runbook-with-steps = Patina reads this as a runbook with { $steps }.
runbook-name = Runbook name
save-as-runbook = Save as runbook
path-of-a-file-md-for-markdown-xhtml-for = Path of a file: .md for Markdown, .xhtml for Confluence
save-as-file = Save as file
upload-to-wiki = Upload to wiki…
wiki-settings = Wiki settings…
set-up-wiki-upload = Set up wiki upload…
upload-to-confluence = Upload to Confluence…
confluence-settings = Confluence settings…
set-up-confluence-upload = Set up Confluence upload…
uploading = Uploading…
path-exists-write-over-it = { $path } exists. Write over it?
overwrite = Overwrite
upload-the-page-title-to-the-wiki-at-url = Upload the page “{ $title }” to the wiki at { $url }?
approve-url-as-the-wiki-for-uploads-only = Approve { $url } as the wiki for uploads? Only pages you upload yourself go there, each after asking.
approve-and-save = Approve and save
upload-the-page-title-to-the-space-space-of = Upload the page “{ $title }” to the space { $space } of Confluence at { $url }?
approve-url-as-the-confluence-site-for = Approve { $url } as the Confluence site for uploads? Only pages you upload yourself go there, each after asking.
documentation-from-command-blocks = Documentation from command blocks
write-with-ai = Write with AI

# docs_confluence
api-token-or-personal-access-token-empty-keep = API token or personal access token (empty: keep the saved one)
confluence-upload = Confluence upload
pages-go-to-a-space-of-confluence-through-its = Pages go to a space of Confluence through its REST API. The address must be HTTPS; for Confluence Cloud it ends in /wiki. Cloud takes the e-mail of your account and an API token, Data Center a personal access token (leave the e-mail empty). The token is kept in the system keyring.
address-e-g-https-example-atlassian-net-wiki = Address, e.g. https://example.atlassian.net/wiki
space-key = Space key
parent-page-id-optional = Parent page id (optional)
e-mail-cloud-only = E-mail (Cloud only)
remove-confluence-upload = Remove Confluence upload
type-the-key-of-the-space-the-pages-go-to = Type the key of the space the pages go to.
the-parent-page-id-is-a-number-or-empty = The parent page id is a number (or empty).
type-the-token-and-for-confluence-cloud-the-e = Type the token, and for Confluence Cloud the e-mail address of your account (no spaces).
no-token-is-saved-for-confluence-enter-it-in = No token is saved for Confluence; enter it in the Confluence settings.
confluence-is-set-up-for-uploads = Confluence is set up for uploads.
confluence-upload-removed = Confluence upload removed.

# gate
the-system-policy-does-not-allow-the-ai = The system policy does not allow the AI assistant.
the-system-policy-does-not-allow-the-ai-agent = The system policy does not allow the AI agent mode.
the-ai-assistant-is-switched-off-settings-ai = The AI assistant is switched off (Settings → AI assistant).
this-ai-provider-is-no-longer-in-the-settings = This AI provider is no longer in the settings.
this-ai-provider-is-not-approved-approve-it = This AI provider is not approved; approve it in Settings → AI assistant.
the-system-policy-does-not-allow-this-ai = The system policy does not allow this AI provider.
not-sent-the-data-is-classified-data-this = Not sent: the data is classified “{ $data }”, this provider may only get data up to “{ $provider }”.
the-semantic-search-only-uses-an-ollama = The semantic search only uses an Ollama server on this computer.

# keys
the-key-is-too-long-to-be-saved = The key is too long to be saved.
the-api-key-was-saved-for-another-address-of = The API key was saved for another address of this provider; enter it again in Settings → AI assistant.

# levels
ai-levels-toml-line-line-the-entry-is-left-out = ai-levels.toml, line { $line }: the entry is left out.
ai-levels-toml-line-line-not-understood = ai-levels.toml, line { $line }: not understood, ignored.
ai-levels-toml-line-line-the-level-names-are = ai-levels.toml, line { $line }: the level names are not usable; the usual ones count.
ai-levels-toml-is-too-large-and-was-not-read = ai-levels.toml is too large and was not read.
ai-levels-toml-could-not-be-read-error = ai-levels.toml could not be read: { $error }

# levels_app
no-own-level = No own level
this-pane-counts-as-level = This pane counts as “{ $level }”.
this-pane-is-unclassified-and-counts-as-level = This pane is unclassified and counts as “{ $level }”.
ai-level-for-this-pane = AI level for this pane
the-classification-levels-could-not-be-saved = The classification levels could not be saved: { $error }

# ai
the-ai-assistant-is-off-switch-it-on-and = The AI assistant is off. Switch it on and approve a provider in the settings.

# provider
openai-compatible = OpenAI-compatible
enter-the-url-of-the-provider = Enter the URL of the provider.
the-url-is-too-long = The URL is too long.
the-url-must-start-with-https-or-http-for = The URL must start with https:// (or http:// for this computer).
a-user-name-or-password-does-not-belong-in = A user name or password does not belong in the URL.
the-url-has-no-valid-host-name = The URL has no valid host name.
the-url-has-an-invalid-port = The URL has an invalid port.
the-url-may-only-have-a-path-no-spaces-or = The URL may only have a path: no ?, #, spaces or control characters.
plain-http-is-only-allowed-to-this-computer = Plain http:// is only allowed to this computer (localhost, 127.0.0.1, ::1); use https://.
ai-toml-line-line-the-provider-is-left-out = ai.toml, line { $line }: the provider is left out ({ $what }).
id-name-kind-and-url-are-needed = id, name, kind and url are needed
its-id-is-invalid-or-taken = its id is invalid or taken
too-many-providers = too many providers
ai-toml-line-line-not-understood-ignored = ai.toml, line { $line }: not understood, ignored.
ai-toml-is-too-large-the-ai-assistant-stays = ai.toml is too large; the AI assistant stays off.
ai-toml-could-not-be-read-error-the-ai = ai.toml could not be read ({ $error }); the AI assistant stays off.

# rights
read-only = Read only
suggest = Suggest
run-after-approval = Reads free, ask before changes
autonomous = Autonomous

# settings
enter-a-name = Enter a name.
a-model-name-has-no-spaces-or-special = A model name has no spaces or special characters.
the-key-may-only-have-visible-ascii = The key may only have visible ASCII characters (at most 4096).
key-saved = key saved
keyring-locked = keyring locked
no-key = no key
no-keyring = no keyring
keyring-error = keyring error
off-nothing-is-ever-sent-to-a-provider-on = Off: nothing is ever sent to a provider. On: only what you attach in the chat, with your question, goes to the provider you chose.
no-providers-yet-add-ollama-on-this-computer = No providers yet. Add Ollama on this computer or an OpenAI-compatible API.
not-approved = not approved
add-provider = Add provider
e-g-ollama-here = e.g. Ollama here
https-only-plain-http-only-to-this-computer = https:// only; plain http:// only to this computer (localhost, 127.0.0.1, ::1).
type-it-or-list-the-provider-s-models-the = Type it, or list the provider's models (the provider must be saved and approved).
list-models = List models
the-provider-lists-no-models = The provider lists no models.
paste-the-key = Paste the key
kept-in-the-system-keyring-never-in-a-file = Kept in the system keyring, never in a file. Now: { $state }.
not-approved-for-url-nothing-is-sent-to-it = Not approved for { $url }: nothing is sent to it until you save and approve it.
approve-url-as-a-target-of-ai-requests-your = Approve { $url } as a target of AI requests? Your questions and what you attach go there.
save-the-changes-to-name = Save the changes to “{ $name }”?
delete-this-provider-and-its-key = Delete this provider and its key?
remove-the-key-from-the-keyring = Remove the key from the keyring?
remove-key = Remove key

# settings_levels
give-min-to-max-different-names-separated-by = Give { $min } to { $max } different names, separated by commas, lowest first.
enter-a-valid-host-name = Enter a valid host name.
choose-a-level-for-the-host = Choose a level for the host.
each-provider-only-gets-data-up-to-its-own = Each provider only gets data up to its own level. Data without a level counts as the highest.
lowest-first-levels-are-given-by-name-a-level = Lowest first. Levels are given by name: a level renamed here counts as unclassified.
level-names = Level names
unclassified-data-counts-as-highest-and-only = Unclassified data counts as “{ $highest }” and only goes to a provider of that level. A provider without a level only gets “{ $lowest }” data.
no-level-only-lowest = No level (only “{ $lowest }”)
provider = Provider
unclassified = Unclassified
level = Level
host-name-e-g-db1-example-com = Host name, e.g. db1.example.com
add-host-level = Add host level
broadcast-group = Broadcast group
a-pane-gets-its-own-level-from-its-context = A pane gets its own level from its context menu, “AI level for this pane…”, until Patina ends. A pane counts as the highest level of its own, its host's, its broadcast groups' and the active workspace's.
replaces-what-is-found-in-every-text-before = Replaces what is found in every text before it is sent, as the evidence log does (e.g. [IP-1]). The chat says how many places.
own-patterns-are-those-of-the-evidence-log = Own patterns are those of the evidence log.

# upload
the-wiki-token-was-saved-for-another-address = The wiki token was saved for another address; enter it again in the wiki settings.
no-wiki-is-set-up-for-uploads = No wiki is set up for uploads.
the-wiki-s-address-is-not-approved-save-it = The wiki's address is not approved; save it again to approve it.
the-wiki-could-not-be-reached-error = The wiki could not be reached: { $error }
the-wiki-answered-with-error-status = The wiki answered with error { $status }.
the-wiki-answered-with-error-status-text = The wiki answered with error { $status }: { $text }

# read commands (classify.rs)
classify-empty = The command is empty.
classify-too-long = The command is too long to be checked.
classify-hidden = The command holds control or invisible characters, or several lines.
classify-unclosed-quote = The command has an unclosed quote.
classify-redirection = Redirections (<, >, here-documents, process substitution) can write, so the command is not a read command.
classify-expansion = Command substitution, variables and history expansion ($, backquotes, !) are not allowed in a read command.
classify-grouping = Background jobs, subshells and groups (&, parentheses, braces) are not allowed in a read command.
classify-backslash = Backslashes are not allowed in a read command.
classify-comment = Comments are not allowed in a read command.
classify-caret = A word that starts with ^ is not allowed in a read command (older fish takes it as a redirection).
classify-glob = Unquoted *, ?, [, ] and a leading ~ are not allowed in a read command: the shell would turn them into other words. Quote patterns.
classify-assignment = Setting variables before a command is not allowed in a read command.
classify-syntax = The command could not be understood as a plain list of commands (a quote inside a word, an empty command, a trailing operator or too many commands).
classify-path = { $program } is a path: only the bare names of read programs run without asking.
classify-not-listed = { $program } is not on the list of read programs, so it may change something.
classify-option = The option or argument { $option } is not allowed for { $program } in a read command.
classify-operands = { $program } got other arguments than a read command may have.
classify-device = Paths that may lead to a device (/dev) are not read commands.
classify-credential = The command names a credential (keys, tokens, password files, Patina's own folders). The AI never gets these, at no level.

# second channel (exec.rs)
exec-no-shared-connection = The pane has no shared ssh connection of Patina's, so the read command cannot run beside it.
exec-timed-out = The command did not end in time and was stopped.
exec-too-large = The command printed too much and was stopped.
exec-cancelled = The command was stopped.
exec-not-started = { $program } could not be started.

# tools, panic
plugin-data-not-listed = This plugin is not on the list of plugins whose data the agent may read (Settings → AI assistant).
case-note-no-case = No case file is open.
case-note-limit = The agent may add at most { $count } entries to the case file in one run.
case-note-added = Added to the open case file.
read-file-bad-path = The path is empty or holds a quote or control character.
panic-nothing-running = No AI agent is running.
panic-done = Panic: stopped. { $ran } commands had run, { $aborted } were ended, { $dropped } waiting commands were dropped.
panic-killed = Ended on the invisible channel: { $command }
panic-ended = Ended in its pane: { $command }
panic-interrupted = Ctrl+C was sent to the pane: { $command }
panic-left = Left alone (the shell marks no commands, so it cannot be told from yours): { $command }
panic-autonomous-off = Autonomous mode is off.
panic-rights-revoked = The agent's rights are taken back: the level is “Reads free, ask before changes” again.
panic-case-entries = { $count } case file entries the agent wrote stay (the case file only grows).
cmd-ai-panic = AI agent: panic (stop everything)
running-beside-the-pane = Running beside the pane, nothing is typed there…

# documentation from sessions (session_doc.rs, agent/draft_app.rs)
cmd-ai-agent-runbook = AI agent: write a runbook from this session…
cmd-ai-agent-hostnote = AI agent: write a host note from this session…
cmd-ai-agent-runbook-case = AI agent: write a runbook from the case file…
cmd-ai-agent-hostnote-case = AI agent: write a host note from the case file…
doc-provenance = Created with the AI assistant on { $date } from session { $session }.
doc-draft-made = The draft is shown to the user, who reviews and saves it. Nothing is written yet.
doc-limit-run = The agent may draft at most { $count } documents in one run.
doc-limit-open = Drafts are still waiting for the user; wait until they are saved or discarded.
doc-no-title = The runbook needs a title.
doc-no-command = The runbook needs at least one step with a command.
doc-hidden-in-command = A command holds control or invisible characters; it is refused, not cleaned.
doc-hidden-in-text = The text holds control or invisible characters.
doc-too-large = The text is too large.
doc-not-a-runbook = The draft cannot be written as a runbook that Patina reads back the same.
doc-bad-host = The host must be one plain name (no pattern, no blanks).
doc-empty-note = The note is empty.
doc-pane-has-no-host = That pane is not a host pane; give the host name in "host" only if the user named it.
doc-needs-a-session = Start a run and wait until it is ready, then ask the agent to document it.
doc-no-config-folder = There is no config folder to keep runbooks in.
doc-no-free-name = No free file name for this runbook.
doc-write-failed = Could not be saved: { $error }
doc-info-unreadable = The host info holds entries Patina cannot read; it is not changed.
doc-too-many-entries = The host info is full.
doc-saved-runbook = Saved as the runbook { $name }.
doc-saved-note = Added the host note “{ $name }”.
doc-ask-runbook-session = Write a runbook from this session
doc-ask-note-session = Write a host note from this session
doc-ask-runbook-case = Write a runbook from the case file
doc-ask-note-case = Write a host note from the case file
doc-card-runbook = Runbook draft: { $title }
doc-card-note = Host note draft
doc-card-suspect = The session saw a possible prompt injection before this draft: read it carefully.
doc-card-target-runbook = Saved as a new file { $name } in the runbooks folder.
doc-card-target-note = Added as a new entry of the host info for this host:
doc-card-host = Host
doc-card-redacted = { $count ->
    [one] 1 secret was replaced.
   *[other] { $count } secrets were replaced.
}

# session end (agent/end_app.rs)
session-ended = Session ended: { $requests } requests, { $replies } answers, { $commands } commands. Only this log stays.
session-entry-title = AI session { $session }: { $task }
history-offer-question = Save this session to the case file?
history-offer-hint = { $count ->
    [one] 1 message, secrets replaced, as one entry. Nothing is kept if you discard it.
   *[other] { $count } messages, secrets replaced, as one entry. Nothing is kept if you discard it.
}
history-quit-hint = { $count ->
    [one] Patina is closing. One AI session would be lost. Saved, it becomes one entry of the open case file (secrets replaced).
   *[other] Patina is closing. { $count } AI sessions would be lost. Saved, each becomes one entry of the open case file (secrets replaced).
}
