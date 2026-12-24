#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the signed package repositories for apt, dnf and pacman (the GitHub Pages site) from
# release packages. Every signature made here is checked again with the public key file only.
#
# Usage: packaging/repo/build-repos.sh <packages-dir> <arch-db-dir> <site-dir>
#   packages-dir  patina_<v>_amd64.deb, patina-<v>-1.x86_64.rpm, patina-<v>-1-x86_64.pkg.tar.zst
#                 of every version to keep (already checked with minisign)
#   arch-db-dir   patina.db.tar.zst and patina.files.tar.zst from repo-add (the newest package)
#   site-dir      created here; must not exist yet
# Environment:
#   GNUPGHOME      the keyring with the secret repository key
#   REPO_KEY       the public key (default: packaging/repo/patina-repo.asc)
#   REPO_PASSFILE  a file with the passphrase of the secret key (optional)
#   REPO_FORMATS   the repositories to build (default: "apt rpm arch")
set -eu
umask 022

usage='Usage: build-repos.sh <packages-dir> <arch-db-dir> <site-dir>'
pkgs=${1:?$usage}
archdb=${2:?$usage}
site=${3:?$usage}
root=$(cd "$(dirname "$0")/../.." && pwd)
key=${REPO_KEY:-$root/packaging/repo/patina-repo.asc}
formats=${REPO_FORMATS:-apt rpm arch}
passfile=${REPO_PASSFILE:-}

die() {
    echo "build-repos.sh: $*" >&2
    exit 1
}

# need <command> <apt package>
need() {
    command -v "$1" >/dev/null 2>&1 || die "$1 is missing (sudo apt install $2)"
}

need gpg gnupg
need gpgv gpgv
[ -d "$pkgs" ] || die "no such directory: $pkgs"
[ -f "$key" ] || die "no such key file: $key"
[ -n "$passfile" ] && { [ -f "$passfile" ] || die "no such passphrase file: $passfile"; }
[ ! -e "$site" ] || die "$site exists already"
pkgs=$(cd "$pkgs" && pwd)
mkdir -p "$site"
site=$(cd "$site" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The key: exactly one primary key in the file, and its secret part in GNUPGHOME.
gpg --batch --quiet --with-colons --import-options show-only --import "$key" 2>/dev/null \
    | awk -F: '$1 == "pub" { getline; if ($1 == "fpr") print $10 }' > "$work/fpr"
[ "$(grep -c . "$work/fpr")" -eq 1 ] || die "$key must hold exactly one key"
fpr=$(cat "$work/fpr")
case "$fpr" in
    *[!0-9A-F]* | '') die "unexpected fingerprint: $fpr" ;;
esac
gpg --batch --quiet --list-secret-keys "$fpr" >/dev/null 2>&1 \
    || die "the secret key of $fpr is not in GNUPGHOME"
gpg --batch --yes --quiet --dearmor -o "$work/key.gpg" "$key"

# sign <gpg arguments>: a signature with the repository key, SHA-512.
sign() {
    if [ -n "$passfile" ]; then
        gpg --batch --yes --quiet --local-user "$fpr" --digest-algo SHA512 \
            --pinentry-mode loopback --passphrase-file "$passfile" "$@"
    else
        gpg --batch --yes --quiet --local-user "$fpr" --digest-algo SHA512 "$@"
    fi
}

# check <signature> [file]: verified with the public key file alone.
check() {
    gpgv --keyring "$work/key.gpg" "$@" >"$work/gpgv.log" 2>&1 || {
        cat "$work/gpgv.log" >&2
        die "bad signature: $*"
    }
}

# The versions in the packages folder (exact file names only; plain versions only).
: > "$work/found"
for f in "$pkgs"/*; do
    n=${f##*/}
    case "$n" in
        patina_*_amd64.deb) v=${n#patina_} && v=${v%_amd64.deb} ;;
        patina-*-1.x86_64.rpm) v=${n#patina-} && v=${v%-1.x86_64.rpm} ;;
        patina-*-1-x86_64.pkg.tar.zst) v=${n#patina-} && v=${v%-1-x86_64.pkg.tar.zst} ;;
        *) continue ;;
    esac
    case "$v" in
        *[!0-9.]* | .* | *. | *..* | '') die "not a plain version: $n" ;;
    esac
    echo "$v" >> "$work/found"
done
sort -u -V -r "$work/found" > "$work/versions"
[ -s "$work/versions" ] || die "no packages in $pkgs"
versions=$(paste -sd, "$work/versions" | sed 's/,/, /g')

: > "$site/.nojekyll"
cp "$key" "$site/patina-repo.asc"
sed -e "s/@FINGERPRINT@/$fpr/g" -e "s/@VERSIONS@/$versions/g" \
    "$root/packaging/repo/index.html" > "$site/index.html"

# copy_packages <pattern> <dir>: copies the matching packages, prints how many.
copy_packages() {
    copied=0
    # shellcheck disable=SC2086 # $1 is the file pattern
    for f in "$pkgs"/$1; do
        [ -f "$f" ] || continue
        cp "$f" "$2/"
        copied=$((copied + 1))
    done
    [ "$copied" -gt 0 ] || die "no $1 in $pkgs"
    echo "$copied"
}

build_apt() {
    need apt-ftparchive apt-utils
    need gzip gzip
    pool="$site/apt/pool/main/p/patina"
    dist="$site/apt/dists/stable"
    mkdir -p "$pool" "$dist/main/binary-amd64"
    count=$(copy_packages 'patina_*_amd64.deb' "$pool")
    (cd "$site/apt" && apt-ftparchive packages pool) > "$work/Packages"
    [ "$(grep -c '^Package: patina$' "$work/Packages")" -eq "$count" ] \
        || die "Packages does not list every .deb"
    cp "$work/Packages" "$dist/main/binary-amd64/Packages"
    gzip -9n < "$work/Packages" > "$dist/main/binary-amd64/Packages.gz"
    # Made outside the dist folder: an empty Release in it would list itself.
    apt-ftparchive -c "$root/packaging/repo/apt-ftparchive.conf" release "$dist" > "$work/Release"
    grep -q ' main/binary-amd64/Packages$' "$work/Release" || die "Release lists no Packages"
    mv "$work/Release" "$dist/Release"
    sign --clearsign -o "$dist/InRelease" "$dist/Release"
    sign --armor --detach-sign -o "$dist/Release.gpg" "$dist/Release"
    check "$dist/InRelease"
    check "$dist/Release.gpg" "$dist/Release"
    echo "apt: $count packages"
}

build_rpm() {
    need rpmsign rpm
    need rpmkeys rpm
    need createrepo_c createrepo-c
    dir="$site/rpm"
    mkdir -p "$dir"
    count=$(copy_packages 'patina-*-1.x86_64.rpm' "$dir")
    set -- --define "_gpg_name $fpr" --define "_gpg_digest_algo sha512"
    if [ -n "$passfile" ]; then
        set -- "$@" --define \
            "_gpg_sign_cmd_extra_args --batch --pinentry-mode loopback --passphrase-file $passfile"
    fi
    # rpm 6 signs the v6 packages it builds only in a form older rpm (AlmaLinux 9: 4.16) does
    # not see: the v4 header signature as well.
    if rpmsign --help 2>/dev/null | grep -q -e '--rpmv4'; then
        set -- "$@" --rpmv4
    fi
    rpmsign --addsign "$@" "$dir"/*.rpm >"$work/rpmsign.log" 2>&1 || {
        cat "$work/rpmsign.log" >&2
        die "rpmsign failed"
    }
    # A database of its own with only the public key: the system's keys play no part.
    mkdir -p "$work/rpmdb"
    rpmkeys --dbpath "$work/rpmdb" --import "$key"
    rpmkeys --dbpath "$work/rpmdb" --checksig "$dir"/*.rpm > "$work/checksig" 2>&1 || {
        cat "$work/checksig" >&2
        die "rpm signature check failed"
    }
    [ "$(grep -c ' signatures OK$' "$work/checksig")" -eq "$count" ] || {
        cat "$work/checksig" >&2
        die "not every rpm is signed"
    }
    for f in "$dir"/*.rpm; do
        legacy=$(rpm --dbpath "$work/rpmdb" -qp --qf '%{RSAHEADER:pgpsig}' "$f" 2>/dev/null) || legacy=
        case "$legacy" in
            '' | '(none)') die "${f##*/}: no v4 header signature (rpm before 6 would see none)" ;;
        esac
    done
    createrepo_c --quiet --no-database --general-compress-type gz "$dir" >/dev/null
    sign --armor --detach-sign -o "$dir/repodata/repomd.xml.asc" "$dir/repodata/repomd.xml"
    check "$dir/repodata/repomd.xml.asc" "$dir/repodata/repomd.xml"
    echo "rpm: $count packages"
}

# The value after a %KEY% line of a pacman desc file.
desc_value() {
    awk -v key="%$1%" 'found { print; exit } $0 == key { found = 1 }' "$work/desc"
}

build_arch() {
    need tar tar
    need zstd zstd
    need sha256sum coreutils
    dir="$site/arch/x86_64"
    mkdir -p "$dir"
    count=$(copy_packages 'patina-*-1-x86_64.pkg.tar.zst' "$dir")
    for base in patina.db patina.files; do
        [ -f "$archdb/$base.tar.zst" ] || die "missing: $archdb/$base.tar.zst"
    done
    # The database lists exactly the newest package, with its checksum.
    tar --zstd -tf "$archdb/patina.db.tar.zst" | grep '/desc$' > "$work/entries" || true
    [ "$(grep -c . "$work/entries")" -eq 1 ] || die "patina.db.tar.zst must list exactly one package"
    tar --zstd -xOf "$archdb/patina.db.tar.zst" "$(cat "$work/entries")" > "$work/desc"
    file=$(desc_value FILENAME)
    sum=$(desc_value SHA256SUM)
    newest=$(head -n 1 "$work/versions")
    [ "$file" = "patina-$newest-1-x86_64.pkg.tar.zst" ] \
        || die "patina.db lists '$file', not the newest package ($newest)"
    [ -f "$dir/$file" ] || die "patina.db lists $file, which is not in $pkgs"
    (cd "$dir" && printf '%s  %s\n' "$sum" "$file" | sha256sum -c --quiet - >/dev/null 2>&1) \
        || die "patina.db: the checksum of $file does not match"
    # Real copies, no symlinks (Pages does not serve them reliably).
    for base in patina.db patina.files; do
        cp "$archdb/$base.tar.zst" "$dir/$base.tar.zst"
        cp "$archdb/$base.tar.zst" "$dir/$base"
    done
    # Binary signatures next to every file (pacman: SigLevel = Required).
    for f in "$dir"/*.pkg.tar.zst "$dir/patina.db" "$dir/patina.db.tar.zst" \
        "$dir/patina.files" "$dir/patina.files.tar.zst"; do
        sign --detach-sign -o "$f.sig" "$f"
        check "$f.sig" "$f"
    done
    echo "pacman: $count packages, database with $newest"
}

# shellcheck disable=SC2086 # a list of words
for format in $formats; do
    case "$format" in
        apt) build_apt ;;
        rpm) build_rpm ;;
        arch) build_arch ;;
        *) die "unknown format: $format" ;;
    esac
done
echo "Key $fpr, versions $versions: $site"
