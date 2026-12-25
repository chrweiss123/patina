# Secrets

Many servers want an API token. A plugin never sees it: the user types it into Patina, Patina
keeps it in the system keyring and adds it to the requests that ask for it, only for the servers
it is meant for (API 2).

## One token: `[secret]`

```toml
rights = ["network"]

[network]
hosts = ["alarms.example.com"]

[secret]
label = "API token"                       # what the user is asked for (at most 40 characters)
label_de = "API-Token"                    # optional
header = "Authorization"                  # the header it goes in
prefix = "Bearer "                        # optional, put before the token (at most 32 bytes)
hosts = ["alarms.example.com"]            # optional: its servers (default: all of [network])
```

A request asks for it with `"secret": true` (Rust: `Fetch::secret()`):

```json
{"fetch":[{"id":"alarms","url":"https://alarms.example.com/api","secret":true}]}
```

Patina sends `Authorization: Bearer <token>`, but only if the server is in `secret.hosts` and
the user approved it.

## More tokens: secret settings fields

A plugin can have up to 3 more tokens as settings fields of type `secret` (Patina 0.12). Each
one has its own header, prefix and servers:

```toml
[[setting]]
key = "ticket-token"
type = "secret"
label = "Ticket system token"
description = "Personal access token of the ticket system."
header = "X-Api-Key"
hosts = ["tickets.example.com"]
```

A request names the field: `"secret": "ticket-token"` (Rust: `Fetch::secret_named("ticket-token")`).
A secret field never appears in `settings` of the request.

## What Patina does

- The user enters the token on the plugin's page. Patina keeps it only in the system keyring
  (Secret Service, such as GNOME Keyring or KWallet), never in a file, a log or an export.
- The token is bound to the plugin and its signing key. It goes when the plugin is removed
  (unless the user unticks that).
- The plugin may not set the token's header itself.
- Wherever a response repeats the token, Patina replaces it with `•••`.
- An update keeps the saved token only if it is signed with the same key and sends the token
  the same way (header, prefix) to the same servers. Otherwise the token is removed before the
  update is installed, and the user enters it again.

## When there is no token

The response then has an `error` instead of a status:

| `error` | What to tell the user |
|---|---|
| `secret-missing` | no token saved yet: "enter the token in Settings → Plugins" |
| `secret-locked` | the keyring is locked; requests in the background never ask to unlock it |
| `secret-unavailable` | there is no keyring on this system |

## Rules for the header

`header` is a header name of letters, digits and `-`. It may not be one that frames the request
or carries something else: `host`, `content-length`, `content-type`, `transfer-encoding`,
`connection`, `keep-alive`, `te`, `trailer`, `upgrade`, `cookie`, `proxy-authorization`,
`proxy-connection`, `user-agent`, `accept`, `accept-encoding`.

## Limits to know

- Any program of the user can read Secret Service items; there is no lock per application.
- A server that echoes the token in another encoding (base64, URL encoding) is not caught by
  the `•••` replacement.
- Ask only for the scopes your plugin needs, and say so in the field's description.
