# Self-hosted CI runners (build VM)

Three GitHub Actions runners in locked-down containers on the build VM, for the fast checks
(`checks.yml`: formatting and clippy, the tests, the fuzz seeds). Nothing that goes into a
release is built there; the release job, packages, signing and everything with secrets stay on
GitHub's runners.

## What keeps them safe

- Only pushes to this repository run there. Pull requests never do (`runs-on` in `checks.yml`);
  the repository also requires approval for every outside contributor.
- No secret reaches them: the jobs there use the read-only `GITHUB_TOKEN` only.
- A container per runner: user 2001, no capabilities, no new privileges, read-only root file
  system, no Docker socket, 6 cores at a low priority, 16 GiB (like a GitHub-hosted runner), 4096 processes, a 30 GiB file
  system of its own (a file, mounted with `nosuid,nodev`), a `/tmp` in RAM that cannot run programs (`noexec`).
- Network (`firewall.sh`): TCP 80 and 443 to the internet and DNS to Quad9 only; no private
  address, no host service (ssh, panel, databases), no IPv6.
- Every job starts with an empty job folder (`/work/job`: `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
  the tool cache are in it) and an empty home (`hooks/`): nothing of an earlier job stays, not
  even a downloaded crate. Programs of a job run from there, never from `/tmp`. The containers
  restart every night when idle.

## Set up

On the VM, as root, from this folder (the token is used once and not stored):

    gh api -X POST repos/OWNER/REPO/actions/runners/registration-token --jq .token \
      | ssh VM 'cd ci-runner && sudo env REPO=OWNER/REPO bash setup.sh'

Switch on: `gh variable set CI_RUNNER -b patina-ci`. Switch off (GitHub's runners again):
`gh variable delete CI_RUNNER`. Update the runner: change `RUNNER_VERSION` and
`RUNNER_SHA256` in the `Dockerfile`, run `setup.sh` again and `systemctl restart ghci-runner@N`.

Fewer runners: lower `runners` in `setup.sh` and run it again (it stops the runners beyond the
count), then remove them on GitHub: `gh api repos/OWNER/REPO/actions/runners --jq
'.runners[] | "\(.id) \(.name)"'` and `gh api -X DELETE repos/OWNER/REPO/actions/runners/ID`.
Their work file system (`/srv/ghci/workN.img`) goes by hand.
