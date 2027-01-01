# Releasing Patina

How a version gets from `main` to a signed GitHub release, the package repositories and the
AUR. CI does the building, signing and publishing; by hand are only the version, the
changelog, the tag and the approval.

## 1. Version and changelog

On a work branch, before merging into `main`:

- `Cargo.toml`: `version = "X.Y.Z"`, and the matching entry in `Cargo.lock` (any local
  `cargo build` or `cargo check` updates it; CI builds with `--locked`, so commit it).
- `CHANGELOG.md`: a new section at the top, in the format the file already uses:

  ```markdown
  ## [X.Y.Z] - 2027-01-31

  ### Highlights

  - Three to eight short lines: what makes this version worth installing.

  ### Added

  - …

  ### Changed

  ### Fixed

  ### Security
  ```

  Keep a Changelog headings only (Added, Changed, Deprecated, Removed, Fixed, Security), each
  with at least one entry; leave out the ones you do not need. `### Highlights` is optional
  and comes first; Patina shows it in "What's new", and it opens the release description.
  A major release ends with `### Known limitations`, one line each; the release
  description lists them too.
  A test checks the file: the current version must be the first section, versions descend,
  every section has a date and entries.
- README, SECURITY.md and docs/ for what changed.

The program shows the new section in "What's new" after the update, so write for users.

## 2. Release notes

The description of the GitHub release is made from the version's section by
[`ci/release_notes.py`](ci/release_notes.py); nobody writes it by hand. Look at it before
tagging:

```bash
python3 -I -B ci/release_notes.py X.Y.Z
```

It prints, in this order: the paragraphs right below the version heading (if any), the
highlights, the security entries, the changes and removals, a block "Install / verify" (the
package commands of this version, the minisign check, the package repositories) and a link
to the whole section in `CHANGELOG.md` at the tag.

- The changelog link points to the tag. For releases before 0.6.0, whose tags hold no
  `CHANGELOG.md`, it points to `main` instead (`CHANGELOG_SINCE` in the script).
- Highlights: the entries of `### Highlights` as written (at most 8). Without that section
  the script takes the first five entries of Added (entries starting with "CI:" left out),
  topped up to three from Changed, then Fixed, each cut to its first sentence. For a larger
  release, write the highlights yourself.
- Security, Changed, Removed, Deprecated: each entry cut to its first sentence, at most 8 per
  part; the rest is counted with a pointer to the full changelog. So the first sentence of an
  entry should stand on its own.
- Without a section for the version the script fails, and so does the release (below).

## 3. Merge and tag

1. Merge the work branch into `main` and push `main`. Wait until CI on `main` is green.
2. Tag the merge commit on `main` with an annotated tag whose message sums up the highlights
   in a few lines:

   ```bash
   git switch main && git pull --ff-only
   git tag -a vX.Y.Z -m "Patina X.Y.Z" -m "- Rules for events
   - System policy for administrators
   - …"
   git push origin vX.Y.Z
   ```

   `git tag -a vX.Y.Z` without `-m` opens the editor instead: first line `Patina X.Y.Z`, a
   blank line, then the highlights. Never move or re-create a published tag.
3. Only plain versions (`vX.Y.Z`) are released. A release candidate (`X.Y.Z-rc.N` in
   `Cargo.toml`, for example `1.0.0-rc.1`) is built and checked by CI like a release, but
   never signed and never in the package repositories or the AUR. It may be tagged
   (`git tag -a vX.Y.Z-rc.N`, first line `Patina X.Y.Z-rc.N (release candidate)`) and shown on
   GitHub as a pre-release with notes only, made by hand:
   `python3 ci/release_notes.py vX.Y.Z-rc.N > notes.md` (put the tag's CI run id in for
   `<run id>`), then `gh release create vX.Y.Z-rc.N --verify-tag --prerelease --title
   "Patina X.Y.Z-rc.N" --notes-file notes.md`. Test it from the artifacts of its CI run
   (`gh run download <run id> -n packages`).
   - An alpha (`X.Y.Z-alpha.N`, for example `2.0.0-alpha.1`) or a beta (`X.Y.Z-beta.N`) is
     handled the same way everywhere in this section: replace `rc` by `alpha` or `beta`, and
     "release candidate" in the tag message by "alpha" or "beta". No other suffix is
     accepted. The order is alpha < beta < rc < the release.
   - Its packages carry `X.Y.Z~rc.N` (deb, rpm) and `X.Y.Zrc.N` (Arch; `X.Y.Z~alpha.N` and
     `X.Y.Zalpha.N` for an alpha), which sort after the previous release and before `X.Y.Z`,
     so the release updates them
     ([`packaging/pkg-version.sh`](packaging/pkg-version.sh); the package jobs check the
     order with dpkg, rpm and pacman). Tarball and AppImage keep `X.Y.Z-rc.N` in their names.
   - CI builds no AUR PKGBUILD and no package repositories for it.
   - An installed candidate is offered the release `X.Y.Z` by the update check, and plugins
     that need `X.Y.Z` (`min_patina`) run on it.
   - The CI run of a tag `vX.Y.Z-rc.N` (also `-alpha.N`, `-beta.N`: any tag with a `-`)
     builds and checks everything, but the job "Sign and publish" is skipped, so the
     pre-release above is never created by CI and "Latest" stays on the last plain release.

## 4. CI on the tag

The tag starts the full CI run (`.github/workflows/ci.yml`, which calls `checks.yml`,
`docs.yml` and at the end `release.yml`): tests (also on Arch Linux in German), stress
tests, formatting and clippy, cargo-deny and cargo-audit, fuzzing, the packages (.deb, .rpm,
Arch, tarball, AppImage) with smoke tests on every target system, the upgrade from an earlier 3.x release in the package repositories, the
example plugins and a dry run of the package repositories. `gh workflow run ci.yml --ref
<branch> -f release_dry_run=true` runs the same on a branch, and the release job on its
artifacts without the environment `release`: nothing is signed or published. The jobs that build what is
released (binary, packages, example plugins, documentation) use no cache on a tag
(`ci/test_release_caches.py` checks this).

The job "Formatting and clippy" prints the release notes for the tag in its log (step
"Release notes from the CHANGELOG (tags)") and fails within a minute when the changelog has
no section for the version; then nothing is published. Fix the changelog on `main`, delete
the tag (it was never published) and tag again.

## 5. Approval and publishing

The job "Sign and publish" runs only after all other jobs passed and waits for an approval
in the environment `release` (GitHub, the run's page, "Review deployments"). Read the notes
in the log of "Formatting and clippy" before approving. Only this job sees the signing
secrets and may write (`contents: write`). It:

1. makes the release notes again from `CHANGELOG.md` and stops before anything is signed or
   published if the section is missing;
2. signs every package with the minisign release key and checks each signature against
   `assets/minisign.pub`, the key built into Patina;
3. builds the official plugin repository (the example plugins, packed and signed with the
   plugin repository key, `index.json` signed and checked against the fingerprint of
   `assets/plugin-repo.pub`; `ci/plugin-repo.sh`, see "The plugin repository key" below; while
   the key is not set up, this is skipped with a warning) and
   takes the documentation of the job plugin-docs (the handbook,
   the plugin book and the SDK's API reference). Both are published with the package
   repositories (step 5), at `/patina/plugins/` and `/patina/docs/` (the plugin book at
   `/patina/docs/plugins/`);
4. creates the GitHub release `vX.Y.Z` (title "Patina X.Y.Z", the notes as its description)
   with all packages and their `.minisig` files. When the job is re-run after a later step
   failed, an existing release with the same files is kept as it is;
5. rebuilds the package repositories for apt, dnf and pacman with this release and the two
   before it (each checked with minisign), signs them with the repository key, checks them
   and pushes them, with the plugin repository and documentation, as the only commit of the
   branch `gh-pages` (`packaging/repo/publish.sh`);
6. commits the new version and checksum of the tarball to the AUR PKGBUILD
   (`packaging/arch/PKGBUILD`) on `main` as `github-actions[bot]`: "AUR PKGBUILD: patina-bin
   X.Y.Z" (only `pkgver`, `pkgrel` and `sha256sums` may change). Pull `main` afterwards. CI
   does not push to the AUR itself: the AUR package `patina-bin` is updated from this file;
7. waits up to ten minutes until GitHub Pages serves the new version, the handbook and this
   release's plugin list (each only a warning when it does not).

### The plugin repository key

The official plugin repository is signed with a key of its own (a hybrid Ed25519 + ML-DSA-87 key
made by `patina --plugin-tool keygen`), not with the minisign key of the release files. The
release job needs two things that only the owner can set up: the secret `PLUGIN_REPO_KEY` and
the file `assets/plugin-repo.pub`. **Until both exist, the release job skips the official plugin
repository**: the step "Is the official plugin repository built?" (`ci/plugin-repo-key.sh`) puts
a warning on the run (`::warning::The official plugin repository is skipped: …`), the plugin
repository is not built and not published (no `/patina/plugins/` on the site), the release
description says so in one line ("the official plugin repository is not part of this release"),
and everything else (packages, signatures, release, package repositories, AUR, handbook) goes on
as usual. Nothing is ever signed with a key made in CI or kept in this repository.

To add it later, make the key on your laptop, never on a CI machine or the build VM:

1. Make the key (a Patina of this version):

   ```bash
   patina --plugin-tool keygen plugin-repo        # plugin-repo.key (secret), plugin-repo.pub
   patina --plugin-tool fingerprint plugin-repo.pub
   ```

2. Store the **whole content** of `plugin-repo.key` as the secret `PLUGIN_REPO_KEY` (the
   environment `release`, next to the other signing secrets). The file never goes into the
   repository, a log or a chat; keep an offline copy.
3. Commit `plugin-repo.pub` as `assets/plugin-repo.pub` (it is public). The release job checks
   the whole repository against it. From the next release on the job builds and publishes the
   official plugin repository; check "Check the result" below for it.
4. Publish the fingerprint on a second channel (the README, the website): a user adds the
   official repository (`https://chrweiss123.github.io/patina/plugins/`) with that fingerprint
   (Settings → Plugins → Repositories); Patina has no repository built in and never takes a key
   from a server.

A new key later means every user adds the repository again with the new fingerprint (Patina
refuses a list signed by another key than the pinned one), so keep the key.

## 6. Check the result

- The release: `gh release view vX.Y.Z` shows the description and the files. Check one
  download:

  ```bash
  gh release download vX.Y.Z -p 'patina-X.Y.Z-x86_64-linux.tar.gz*'
  minisign -Vm patina-X.Y.Z-x86_64-linux.tar.gz -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
  ```

- The package repositories on <https://chrweiss123.github.io/patina/>:

  ```bash
  curl -fsSL https://chrweiss123.github.io/patina/apt/dists/stable/main/binary-amd64/Packages | grep '^Version:'
  curl -fsSI https://chrweiss123.github.io/patina/rpm/patina-X.Y.Z-1.x86_64.rpm | head -n 1
  curl -fsSI https://chrweiss123.github.io/patina/arch/x86_64/patina-X.Y.Z-1-x86_64.pkg.tar.zst | head -n 1
  ```

  The apt list shows the three kept versions, the two other lines `HTTP/2 200`.
- The official plugin repository (only once its key is set up, see "The plugin repository
  key"), the handbook and the plugin documentation:

  ```bash
  curl -fsSL https://chrweiss123.github.io/patina/plugins/index.json | head
  curl -fsSI https://chrweiss123.github.io/patina/docs/ | head -n 1
  curl -fsSI https://chrweiss123.github.io/patina/docs/plugins/ | head -n 1
  ```

  The list shows `"generated"` at the time of the tagged commit
  (`git log -1 --format=%ct vX.Y.Z`), the other two lines `HTTP/2 200`. On a system
  with the repository set up: `sudo apt update && apt policy patina`, `dnf --refresh info
  patina` or `sudo pacman -Sy && pacman -Si patina`. If Pages built nothing, start a build
  under Settings, Pages.
- An installed older Patina offers the update ("Check for updates now" in Settings, General);
  installed from a repository, it shows a notice to update with the package manager.

## 7. When something fails

- Before the approval: fix the cause on `main`, delete the unpublished tag
  (`git push origin :refs/tags/vX.Y.Z` and `git tag -d vX.Y.Z`) and tag again.
- In "Sign and publish" after the release was created: use "Re-run failed jobs" on the same
  run; it continues with the same packages. A draft release, or one with other files, must be
  deleted first (the job says so).
- Release descriptions can be made again at any time without touching tags or files:

  ```bash
  python3 -I -B ci/release_notes.py vX.Y.Z > notes.md
  gh release edit vX.Y.Z --notes-file notes.md
  ```

## 8. Checklist for a major release

For the step from the pre-releases to `X.0.0`. Tick every box before tagging `vX.0.0`; the
ones under "After the release" right after it.

### Version

- [ ] `Cargo.toml` and `Cargo.lock`: `X.0.0-rc.N` (or `-beta.N`) becomes `X.0.0`.
- [ ] `CHANGELOG.md`: a new `## [X.0.0] - <date>` above the pre-release sections, which stay
  as they are (an installed pre-release shows only what came after it). It has
  `### Highlights` over the whole major version first, the entries since the last
  pre-release, and `### Known limitations` last (section 1).
- [ ] `SECURITY.md`, "Supported versions": `X.0.x` yes, older majors as decided.
- [ ] `ROADMAP.md`: everything done for `X.0` is ticked.

### Tests

- [ ] The full CI run on `main` is green, with every extra group run at least once on the
  release commit: fuzz, stress, soak, perf, conformance, packages, arch-de, coverage,
  docs.
- [ ] The format tests are green without `PATINA_BLESS` (`cargo test formats::`): what this version
  writes still equals `testdata/formats/pinned/`.
- [ ] The everyday test list of the last pre-release is done on its packages
  (`gh run download <run id> -n packages`).

### Migration

- [ ] The CI jobs "Upgrade from <old>" are green: an earlier 3.x release (the matrix `old` in
  `ci.yml`, with the files of `testdata/upgrade/<major>.<minor>.x/`, written by that release)
  installed from the package repositories, its files in place, then the new package installed
  over it (`ci/upgrade-check.sh`: read without a notice, two starts, every file unchanged byte for
  byte). The repositories keep the last three plain releases, so `old` must be one of the two
  below the new version (those stay when it is published): `python3 -I -B ci/upgrade_old.py` says so (its test
  runs with every push). If not, change `old` (one line) and, for a new minor version, add the
  folder of its files (`testdata/upgrade/README.md`). The vault of those files is opened with its
  password by `src/upgrade_fixtures.rs`. 3.0 has no backward compatibility with 2.x
  ([Upgrading to 3.0](docs/upgrading-to-3.md), `src/first_start.rs`); `testdata/upgrade/2.4.x`
  only serves the tests of that rename. A change of a file format in 3.x is a new format version
  with a migration (docs/formats.md, "How a format changes") and gets its own fixture.

### Documentation

- [ ] The job "Documentation (handbook and plugin book)" is green: both books build, every
  link and anchor resolves, every page is in `docs/SUMMARY.md` and `docs/README.md`
  (`python3 -I -B ci/check_book.py docs`).
- [ ] `docs/formats.md` lists every file Patina writes and says which formats are stable.
- [ ] README, `SECURITY.md`, `CHANGELOG.md` and the handbook describe `X.0.0`; the screenshots
  are current.

### Signatures

- [ ] `assets/minisign.pub` is unchanged, and its key is the one in the README and in
  section 6:

  ```bash
  key=$(sed -n 2p assets/minisign.pub)
  grep -c "$key" README.md RELEASING.md
  ```

- [ ] Every file of the release has a `.minisig` that verifies (section 6), and (once the
  plugin repository key is set up; until then the release says it has no official plugin
  repository) the plugin list verifies against the fingerprint of the plugin repository key
  (a hybrid signature of its own, not minisign):

  ```bash
  mkdir plugin-repo && cd plugin-repo
  for f in repo.pub index.json index.json.sig; do
    curl -fsSLO "https://chrweiss123.github.io/patina/plugins/$f"
  done
  patina --plugin-tool verify . --fingerprint "$(patina --plugin-tool fingerprint ../assets/plugin-repo.pub)"
  ```

- [ ] The fingerprint of the repository key in the README is that of
  `packaging/repo/patina-repo.asc` (the CI job "Package repositories (build)" checks it),
  and the key does not expire:
  `gpg --show-keys packaging/repo/patina-repo.asc` shows no `[expires: …]`.

### After the release

- [ ] The commands of section 6 show `X.0.0` in apt, dnf and pacman.
- [ ] `git log -1 -- packaging/arch/PKGBUILD` on `main` is "AUR PKGBUILD: patina-bin X.0.0",
  and the AUR package `patina-bin` was updated from it.
- [ ] <https://chrweiss123.github.io/patina/docs/> and
  <https://chrweiss123.github.io/patina/docs/plugins/> answer `HTTP/2 200`.
- [ ] An installed pre-release and the last release of the previous major offer the update
  to `X.0.0`.
- [ ] The announcement is posted (below).

### Announcement

The GitHub release description is made from the changelog (section 2). For posts elsewhere
(forums, mailing lists), start from this text and fill in the highlights:

```markdown
# Patina X.0

Patina is a lean terminal for Linux with split panes, made for working on many
servers at once: hosts and host lists, broadcast to chosen panes, SSH tunnels,
command blocks and an evidence log, with plugins in a sandbox.

The file formats stay stable: settings, host lists, snippets, layouts, rules,
tunnels, colour schemes, exports and evidence logs stay readable by every X.y
(https://github.com/chrweiss123/patina/blob/main/docs/formats.md).

Highlights since the previous major:

- …
- …
- …

Install: packages for Ubuntu, Debian, Fedora, AlmaLinux, Arch and an AppImage at
https://github.com/chrweiss123/patina/releases/tag/vX.0.0, or the signed
package repositories for apt, dnf and pacman: https://chrweiss123.github.io/patina/

Verify a download:
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx

Handbook: https://chrweiss123.github.io/patina/docs/
Writing plugins: https://chrweiss123.github.io/patina/docs/plugins/
How Patina is built: https://github.com/chrweiss123/patina#how-patina-is-built
```
