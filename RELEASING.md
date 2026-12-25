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
3. Only plain versions (`vX.Y.Z`) are released. Pre-release tags (`vX.Y.Z-rc1`) are not
   supported: rpm and Arch versions cannot contain `-`, and a deb version `X.Y.Z-rc1` would
   sort above the final `X.Y.Z`.

## 4. CI on the tag

The tag starts the full CI run (`.github/workflows/ci.yml`): tests (also on Arch Linux in
German), stress tests, formatting and clippy, cargo-deny and cargo-audit, fuzzing, the
packages (.deb, .rpm, Arch, tarball, AppImage) with smoke tests on the target systems, the
example plugins and a dry run of the package repositories. Tag builds use no cache.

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
   release key, `index.json` signed and checked against `assets/minisign.pub`;
   `ci/plugin-repo.sh`) and takes the plugin documentation (the book and the SDK's API
   reference). Both are published with the package repositories (step 5), at
   `/patina/plugins/` and `/patina/docs/plugins/`;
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
7. waits up to ten minutes until GitHub Pages serves the new version, and that it serves
   this release's plugin list (both only a warning when they do not).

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
- The official plugin repository and the plugin documentation:

  ```bash
  curl -fsSL https://chrweiss123.github.io/patina/plugins/index.json | head
  curl -fsSI https://chrweiss123.github.io/patina/docs/plugins/ | head -n 1
  ```

  The list shows `"generated"` at the time of the tagged commit
  (`git log -1 --format=%ct vX.Y.Z`), the second line `HTTP/2 200`. On a system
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
