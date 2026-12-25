#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Rebuilds the package repositories (the GitHub Pages site, branch gh-pages) for a release:
# the packages of <tag> from <out-dir> and those of the previous plain releases from GitHub,
# each checked with minisign against the built-in key, then signed into the repositories by
# build-repos.sh. The site is built from scratch every time and pushed as the only commit of
# gh-pages, so it never grows by old packages.
#
# Usage: packaging/repo/publish.sh <tag> <out-dir> <arch-db-dir> <site-dir>
#   out-dir      the packages of <tag> (with their .minisig in the release job)
#   arch-db-dir  patina.db.tar.zst and patina.files.tar.zst for the package of <tag>
#   site-dir     created; must not exist yet
# Environment:
#   GH_TOKEN                          reads the releases (gh)
#   GNUPGHOME, REPO_KEY, REPO_PASSFILE  passed on to build-repos.sh
#   REPO_PUSH=1                       push the site to gh-pages (the release job only; without
#                                     it this is a dry run, which CI does on every run)
#   SITE_EXTRA=<dir>                  more of the site, copied in after the repositories (the
#                                     official plugin repository in plugins/); it must not
#                                     contain anything the repositories use
set -eu
umask 022

usage='Usage: publish.sh <tag> <out-dir> <arch-db-dir> <site-dir>'
tag=${1:?$usage}
out=${2:?$usage}
archdb=${3:?$usage}
site=${4:?$usage}
root=$(cd "$(dirname "$0")/../.." && pwd)
repo=${GITHUB_REPOSITORY:-chrweiss123/patina}
push=${REPO_PUSH:-}
# The current version and the previous plain releases (about 35 MB each).
keep=3

die() {
    echo "publish.sh: $*" >&2
    exit 1
}

version=${tag#v}
case "$tag" in
    v*) ;;
    *) version= ;;
esac
case "$version" in
    *[!0-9.]* | .* | *. | *..* | '')
        echo "Not a plain version ($tag): the package repositories stay as they are."
        exit 0
        ;;
esac
for tool in gh minisign python3; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is missing"
done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

gh release list --repo "$repo" --exclude-drafts --exclude-pre-releases --limit 100 \
    --json tagName -q '.[].tagName' > "$work/tags"
status=0
python3 -I -B "$root/ci/repo_versions.py" "$tag" "$keep" < "$work/tags" > "$work/kept" || status=$?
case "$status" in
    0) ;;
    3)
        if [ "$push" = 1 ]; then
            echo "::warning::A newer release than $tag exists: the package repositories stay as they are."
            exit 0
        fi
        echo "::notice::A newer release than $tag exists (dry run: built anyway)."
        ;;
    *) die "no versions for $tag" ;;
esac
echo "Versions in the repositories: $(paste -sd' ' "$work/kept")"

pkgs="$work/packages"
mkdir -p "$pkgs"
pubkey="$root/assets/minisign.pub"
while read -r t; do
    v=${t#v}
    if [ "$t" = "$tag" ]; then
        # This release: the packages of this run.
        for n in "patina_${v}_amd64.deb" "patina-${v}-1.x86_64.rpm" \
            "patina-${v}-1-x86_64.pkg.tar.zst"; do
            [ -f "$out/$n" ] || die "missing: $out/$n"
            if [ -f "$out/$n.minisig" ]; then
                minisign -Vq -p "$pubkey" -m "$out/$n" -x "$out/$n.minisig" \
                    || die "$n: bad signature"
            elif [ "$push" = 1 ]; then
                die "$out/$n is not signed"
            else
                echo "::notice::$n is not signed (a CI build; dry run)"
            fi
            cp "$out/$n" "$pkgs/"
        done
    else
        # An earlier release: downloaded, every package checked with the built-in key.
        d="$work/releases/$t"
        mkdir -p "$d"
        gh release download "$t" --repo "$repo" -D "$d" \
            -p "patina_${v}_amd64.deb*" -p "patina-${v}-1.x86_64.rpm*" \
            -p "patina-${v}-1-x86_64.pkg.tar.zst*" < /dev/null
        for n in "patina_${v}_amd64.deb" "patina-${v}-1.x86_64.rpm" \
            "patina-${v}-1-x86_64.pkg.tar.zst"; do
            if [ ! -f "$d/$n" ]; then
                echo "::warning::$t has no $n: left out of the repository"
                continue
            fi
            [ -f "$d/$n.minisig" ] || die "$t: $n has no signature"
            minisign -Vq -p "$pubkey" -m "$d/$n" || die "$t: $n: bad signature"
            cp "$d/$n" "$pkgs/"
        done
    fi
done < "$work/kept"

sh "$root/packaging/repo/build-repos.sh" "$pkgs" "$archdb" "$site"

extra=${SITE_EXTRA:-}
if [ -n "$extra" ]; then
    [ -d "$extra" ] || die "SITE_EXTRA is not a folder: $extra"
    for name in apt rpm arch index.html patina-repo.asc .nojekyll; do
        if [ -e "$extra/$name" ] || [ -L "$extra/$name" ]; then
            die "SITE_EXTRA must not contain $name"
        fi
    done
    cp -R "$extra"/. "$site"/
    echo "Added to the site: $(cd "$extra" && find . -mindepth 1 -maxdepth 1 | sort | paste -sd' ')"
fi

if [ "$push" != 1 ]; then
    echo "Dry run: the site is in $site, nothing pushed."
    exit 0
fi
# Like the AUR step of the release job: only for a tag whose commit is on main.
git -C "$root" fetch --no-tags -q origin main
if ! git -C "$root" merge-base --is-ancestor "${GITHUB_SHA:?}" FETCH_HEAD; then
    echo "::warning::The tag is not on main: the package repositories stay as they are."
    exit 0
fi
# One commit without parents, made beside the checkout (its working tree, index and HEAD stay
# as they are), pushed with the credentials of the checkout.
gitdir=$(git -C "$root" rev-parse --absolute-git-dir)
index="$work/index"
(cd "$site" && GIT_INDEX_FILE="$index" git --git-dir="$gitdir" --work-tree=. add -A .)
tree=$(GIT_INDEX_FILE="$index" git --git-dir="$gitdir" write-tree)
commit=$(git --git-dir="$gitdir" -c user.name='github-actions[bot]' \
    -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
    commit-tree "$tree" -m "Package repositories: Patina $version")
git --git-dir="$gitdir" push --force -q origin "$commit:refs/heads/gh-pages"
echo "gh-pages is now $commit (Patina $version)."
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "pushed=$commit" >> "$GITHUB_OUTPUT"
fi
