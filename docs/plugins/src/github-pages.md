# GitHub Pages template

This template publishes your [own repository](repository.md) on GitHub Pages with GitHub
Actions: on every tag it tests and builds your plugins, packs and signs them with the repository
key, writes and signs `index.json`, checks the result with `patina --plugin-tool verify` and
publishes the folder.

[Download the workflow](templates/plugin-repo.yml)

## Set it up

1. **A repository for your plugins** on GitHub: a Cargo workspace with one folder per plugin
   (each with its `manifest.toml`, the crate named like the folder).
2. **A key pair** for the repository, made once on your computer:

   ```sh
   minisign -G -p repo.pub -s repo.key
   ```

   Commit `repo.pub`. Never commit `repo.key`.
3. **Two secrets** (Settings → Secrets and variables → Actions → New repository secret):
   `PLUGIN_REPO_KEY` with the whole content of `repo.key`, and `PLUGIN_REPO_PASSWORD` with its
   password.
4. **Pages from Actions**: Settings → Pages → Source: "GitHub Actions".
5. **The workflow**: save the template below as `.github/workflows/plugin-repo.yml` and set
   `PLUGINS` to your plugin folders (separated by spaces) and `REPO_NAME` to the name users see.
6. **Publish**: bump the `version` in the manifests you changed, then tag and push:

   ```sh
   git tag v1.0.0 && git push origin v1.0.0
   ```

7. **Tell your users** the address, `https://<user>.github.io/<repository>/`, and the key line
   (the second line of `repo.pub`). They enter both in Settings → Plugins → Repositories →
   **Add repository…** (**Address**, **Key**), press **Check**, compare the key and press **Add**
   (see [Adding it in Patina](repository.md#adding-it-in-patina)).

## The workflow

```yaml
{{#include templates/plugin-repo.yml}}
```

## Notes

- The list's `generated` time is the commit time of the tag, so a re-run gives the same files.
  Never publish from an older commit than the last time: Patina refuses an older list as a
  rollback.
- The secret key exists only for one step, in a private temporary folder, and is removed
  afterwards. GitHub hides the secrets in logs.
- Restrict who can push tags (Settings → Rules) and, if you like, protect the `github-pages`
  environment with required reviewers: whoever can run this workflow can sign plugins with your
  key.
- Patina is installed from its apt repository to get `patina --plugin-tool`; the tool works
  without a display.
- Pages may take a few minutes to serve the new files; until then **Fetch** gets the old list.
