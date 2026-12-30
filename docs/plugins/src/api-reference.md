# API reference (Rust SDK)

The Rust SDK `patina-plugin-sdk` has the request and answer types, helpers and the macro that
exports the two functions Patina calls. Its full reference is generated from the source with
rustdoc and published with this book:

**[→ patina_plugin_sdk API reference](api/patina_plugin_sdk/index.html)**

## Add it to your plugin

The SDK lives in Patina's repository (folder `examples/plugins/sdk`); it is not published on
crates.io. Pin the Patina release whose SDK you want:

```toml
[dependencies]
patina-plugin-sdk = { git = "https://github.com/chrweiss123/patina", tag = "v2.3.1" }
```

Patina 2.6.0 comes with SDK 0.9 (plugin API 6; Patina 2.3.1: SDK 0.8, API 5; Patina 2.2 and
2.3.0: SDK 0.7, API 4; Patina 2.0 and 2.1: SDK 0.6, API 3). The SDK is licensed under MIT OR Apache-2.0.

## The most used items

| Item | What it is |
|---|---|
| [`patina_plugin!`](api/patina_plugin_sdk/macro.patina_plugin.html) | exports `patina_alloc` and `patina_call` for your `fn(&Request) -> Response` (only on WebAssembly) |
| [`Request`](api/patina_plugin_sdk/struct.Request.html) | what Patina asks for; [`call()`](api/patina_plugin_sdk/struct.Request.html#method.call) says which call it is |
| [`PaneGit`](api/patina_plugin_sdk/struct.PaneGit.html) | the Git repository of the focused pane in [`Request::git`](api/patina_plugin_sdk/struct.Request.html#structfield.git) (right `pane.git`): `branch`, `upstream`, `remote`, `remote_branch()` |
| [`Call`](api/patina_plugin_sdk/enum.Call.html) | `Command(id)`, `Status`, `Refresh`, `Fetched(for)`, `Hosts`, `Snippets`, `Rules`, `RuleEvent(event)`, `Enrich(iocs)` (API 6), `Other` |
| [`Response`](api/patina_plugin_sdk/struct.Response.html) | the answer: `empty()`, `status()`, `actions()`, `hosts()`, `snippets()`, `rules()`, `fetch()`, `publish()`, `error()` |
| [`Action`](api/patina_plugin_sdk/enum.Action.html) | `Send`, `Status`, `Publish` |
| [`Fetch`](api/patina_plugin_sdk/struct.Fetch.html) | a request for Patina to make: `get()`, `post()`, `header()`, `secret()`, `secret_named()` |
| [`FetchResponse`](api/patina_plugin_sdk/struct.FetchResponse.html) | a response in a `fetched` call: `ok()`, `json()` |
| [`Host`](api/patina_plugin_sdk/struct.Host.html), [`Snippet`](api/patina_plugin_sdk/struct.Snippet.html) | entries for quick connect and the palette |
| [`RuleSuggestion`](api/patina_plugin_sdk/struct.RuleSuggestion.html) | a suggested rule: `on_output()`, `on_command_end()`, `on_connection()`, `on_channel()`, then an action |
| [`layout`](api/patina_plugin_sdk/layout/index.html) | the layout tree of API 5: [`Node`](api/patina_plugin_sdk/layout/struct.Node.html), [`List`](api/patina_plugin_sdk/layout/struct.List.html), [`Item`](api/patina_plugin_sdk/layout/struct.Item.html), [`Update`](api/patina_plugin_sdk/layout/enum.Update.html); answered with `Response::layout()` and `Response::update()` ([Layout](layout.md)) |
| [`sendable()`](api/patina_plugin_sdk/fn.sendable.html) | cleans a text so Patina accepts it in a send action |
| [`limits`](api/patina_plugin_sdk/limits/index.html) | the limits Patina keeps to (`MAX_SEND`, `MAX_FETCHES`, …) |

## Reading a request

```rust
use patina_plugin_sdk::Request;

fn example(request: &Request) {
    let german = request.german();                       // lang == "de"
    let selection = request.selection();                 // not only white space
    let alarms = request.channel("alarm-feed.alarms");   // channel data
    let path = request.setting_text("path");             // a text or choice field
    let count = request.setting_number("min-count");     // a number field
    let on = request.setting_switch("show-zero");        // a switch
    let hosts = request.setting_list("hosts");           // a list field
    let response = request.response("alarms");           // in a fetched call
    let _ = (german, selection, alarms, path, count, on, hosts, response);
}
```

## Writing an answer

```rust
use patina_plugin_sdk::{sendable, Action, Fetch, Response, Target};
use serde_json::json;

fn examples() -> Vec<Response> {
    vec![
        Response::status("3 open alarms", 35),
        Response::publish("alarms", json!({"count": 3})),
        Response::fetch(
            vec![Fetch::get("alarms", "https://alarms.example.com/api").secret()],
            Some("state for the fetched call"),
        ),
        Response::actions(vec![Action::Send {
            to: Target::Next,
            text: sendable("ls -l").unwrap_or_default(),
            enter: false,
        }]),
        Response::error("the server refused the token"),
    ]
}
```

## Testing

The SDK's types work natively, so `cargo test` tests your handler without Patina. The function
[`handle()`](api/patina_plugin_sdk/fn.handle.html) runs a handler on request JSON and returns
the answer JSON, exactly as the module does. See [Testing locally](testing.md).
