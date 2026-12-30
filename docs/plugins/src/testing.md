# Testing

In three steps, from fast to real.

## 1. The logic, natively

Keep the work in plain functions that take data and return data, and test them with `cargo test`
(Rust) or any test runner of your language. Build the trees with the SDK's `Ui` and compare
them, or count nodes and check ids. Test what Patina will send you, not only the good case:

- every export your plugin implements, including an event it does not know,
- empty data, a server that answers an error, a body that is not what you expect,
- the [limits](limits.md): a list of thousands of items, a very long text.

## 2. The package

```sh
patina --plugin-tool pack . my-plugin-1.0.0.patina-plugin --key my-key.key
patina --plugin-tool verify my-plugin-1.0.0.patina-plugin
echo $?        # 0: all is well
```

`verify` reads the package like an install: signature, hashes, manifest, that the `[docks]`,
rights, `[net]`, settings and `[l10n]` agree, that a component imports only what its rights open
(the error names the missing right), that every message the manifest names exists in
`l10n/en.ftl`, and that a Lua file is source text. It never runs the plugin and never uses the
network. Run it in your CI.

## 3. In Patina

Install the package in a Patina of its own, with a separate profile, so that your settings and
secrets are not touched:

```sh
d=$(mktemp -d)
HOME=$d XDG_CONFIG_HOME=$d/config XDG_DATA_HOME=$d/data XDG_STATE_HOME=$d/state patina
rm -r "$d"        # when you are done
```

Install from file, tick the rights, and look at what you added at each dock point. Then switch
the plugin off and on, take a right back and see that the plugin copes with `denied`. Run with
`patina --no-plugins` to see Patina without plugins.

Test the update path too: pack a second version that asks for one more right and install it over
the first; the user is asked again, and the old consent is kept for the rest.
