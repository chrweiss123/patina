#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""The description of a GitHub release, made from the version's section of CHANGELOG.md.

Usage: release_notes.py <version> [CHANGELOG.md] [--no-plugin-repo]
The version may be written 0.11.0 or v0.11.0. With --no-plugin-repo (the release job could not
build the official plugin repository: no key yet) the notes say so in one line. Prints Markdown,
in this order:

1. Paragraphs right below the version heading ("First public release."), then, when
   assets/screenshots/release-<X.Y.Z>.png exists next to the changelog, one image line for
   it (alt text: the first line of release-<X.Y.Z>.txt beside it) from the tag on
   raw.githubusercontent.com (from main for a pre-release, like the changelog link).
2. Highlights: the entries of "### Highlights" when the section has one (as written, at most
   8). Otherwise the first 5 entries of "### Added" (entries starting with "CI:" left out),
   topped up to 3 from "### Changed", then "### Fixed", each cut to its first sentence.
3. Security: the entries of "### Security", cut to their first sentence (at most 8).
4. Notes and changes: the entries of "### Removed", "### Deprecated" and "### Changed" that
   are not a highlight already, cut to their first sentence (at most 8).
5. Known limitations: the entries of "### Known limitations" (a major release), cut to their
   first sentence (at most 16).
6. (--no-plugin-repo) One line: the official plugin repository is not part of this release.
7. Install / verify: the package commands for this version, the minisign check with the key
   in assets/minisign.pub and the setup of the package repositories. A pre-release
   (X.Y.Z-alpha.N, X.Y.Z-beta.N or X.Y.Z-rc.N) gets the file names of its packages (X.Y.Z~rc.N
   for deb and rpm, X.Y.Zrc.N for Arch, as packaging/pkg-version.sh makes them) and a pointer
   to its CI artifacts instead of the signature check and the package repositories: a
   pre-release is never signed with the release key and never in the repositories.
8. A link to the whole section in CHANGELOG.md at the tag (on main for releases before 0.6.0,
   whose tags hold no CHANGELOG.md, and for pre-releases, whose tag may not exist), with
   the number of entries.

A long first sentence is cut at a colon or semicolon, else at a comma or word with "…".
Exit codes: 0 printed; 1 the changelog has no section for the version, or it has no entries;
2 bad arguments or a file that cannot be read.
Python standard library only.
"""

import os
import re
import sys

REPO = "chrweiss123/patina"
PAGES = "https://chrweiss123.github.io/patina"
# The OpenPGP key of the package repositories (packaging/repo/patina-repo.asc, SECURITY.md).
REPO_KEY = "D8843B9E589567E2302068E2AE6B3F4616BB163A"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PUBKEY_FILE = os.path.join(ROOT, "assets", "minisign.pub")
# The first release with an Arch package (.pkg.tar.zst) among its files.
ARCH_PACKAGE_SINCE = (0, 8, 0)
# The first release whose tag holds CHANGELOG.md; older ones link to it on main.
CHANGELOG_SINCE = (0, 6, 0)

MAX_HIGHLIGHTS = 8
AUTO_HIGHLIGHTS = 5
MIN_HIGHLIGHTS = 3
MAX_LISTED = 8
MAX_LIMITS = 16
# A first sentence longer than this is cut further.
MAX_CHARS = 180

# A pre-release as RELEASING.md section 3 allows it (packaging/pkg-version.sh): alpha, beta or
# release candidate.
CANDIDATE = re.compile(r"^(\d+\.\d+\.\d+)-((alpha|beta|rc)\.\d+)$")
# What the notes call a pre-release, by its stage.
STAGE_NAMES = {"alpha": "an alpha version", "beta": "a beta version", "rc": "a release candidate"}
VERSION = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)(?:[-+][0-9A-Za-z.+-]*)?$")
HEADING = re.compile(r"^##\s+\[?v?(\d+\.\d+\.\d+)\]?(.*)$")
CANDIDATE_HEADING = re.compile(r"^-((?:alpha|beta|rc)\.\d+)(?:\]|\s|$)")
ABBREVIATIONS = ("e.g.", "i.e.", "etc.", "vs.", "cf.")


def parse_version(text):
    """(numbers, the version as written without "v"), or None."""
    match = VERSION.match(text.strip())
    if not match:
        return None
    return tuple(int(part) for part in match.groups()), text.strip().removeprefix("v")


class Section:
    """One version of the changelog: its heading, paragraphs and sub-sections."""

    def __init__(self, version, heading):
        self.version = version
        self.heading = heading
        self.paragraphs = []
        self.parts = {}

    def entries(self, kind):
        return self.parts.get(kind, [])

    def count(self):
        return sum(len(items) for items in self.parts.values())


def parse(text):
    """The sections of a Keep a Changelog file, by version ("0.11.0"; the newest section of
    that release). A pre-release's section is also listed by its version ("1.0.0-rc.2",
    "2.0.0-alpha.1")."""
    sections = {}
    current = None
    kind = None
    item = None
    paragraph = None

    def flush():
        nonlocal item, paragraph
        if item is not None and current is not None and kind is not None and item.strip():
            current.parts.setdefault(kind, []).append(" ".join(item.split()))
        if paragraph is not None and current is not None and kind is None:
            current.paragraphs.append(" ".join(paragraph.split()))
        item = paragraph = None

    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("## "):
            flush()
            match = HEADING.match(stripped)
            current = kind = None
            if match:
                current = Section(match.group(1), stripped[3:].strip())
                sections.setdefault(current.version, current)
                # A pre-release's section is also found by its whole version.
                candidate = CANDIDATE_HEADING.match(match.group(2))
                if candidate:
                    sections.setdefault(f"{current.version}-{candidate.group(1)}", current)
        elif stripped.startswith("#"):
            flush()
            if stripped.startswith("### ") and current is not None:
                kind = stripped[4:].strip()
        elif current is None:
            continue
        elif stripped.startswith(("- ", "* ")) and kind is not None:
            flush()
            item = stripped[2:]
        elif not stripped:
            flush()
        elif item is not None and line[:1] in (" ", "\t"):
            item += " " + stripped
        elif kind is None:
            paragraph = stripped if paragraph is None else paragraph + " " + stripped
        else:
            flush()
    flush()
    return sections


def balanced(text):
    """No code span, bold run, quote or bracket is left open."""
    return (text.count("`") % 2 == 0 and text.count("**") % 2 == 0
            and text.count('"') % 2 == 0
            and text.count("(") == text.count(")") and text.count("[") == text.count("]"))


def first_sentence(text):
    """The text up to the end of its first sentence (outside code, quotes and brackets)."""
    depth = 0
    code = False
    for index, char in enumerate(text):
        if char == "`":
            code = not code
        elif code:
            continue
        elif char in "([":
            depth += 1
        elif char in ")]":
            depth = max(0, depth - 1)
        elif char in ".!?" and depth == 0:
            rest = text[index + 1:]
            if not rest.startswith(" ") or not rest.strip():
                continue
            following = rest.lstrip()[0]
            if not (following.isupper() or following in "\"*`("):
                continue
            if text[: index + 1].endswith(ABBREVIATIONS):
                continue
            return text[: index + 1]
    return text


def clause(head, separators):
    """The position of the last separator after the first 40 characters that leaves nothing
    open before it, or 0."""
    cut = max(head.rfind(separator) for separator in separators)
    while cut >= 40:
        if balanced(head[:cut]):
            return cut
        cut = max(head.rfind(separator, 0, cut) for separator in separators)
    return 0


def shorten(text, limit=MAX_CHARS):
    """The first sentence; when that is longer than `limit`, cut at a clause."""
    sentence = first_sentence(text).strip()
    if len(sentence) <= limit:
        return sentence
    head = sentence[:limit]
    # A colon or semicolon ends a complete thought: close it with a full stop.
    cut = clause(head, (": ", "; "))
    if cut:
        return head[:cut].rstrip(" ,") + "."
    cut = clause(head, (", ", " ("))
    if cut:
        return head[:cut] + " …"
    cut = head.rfind(" ")
    while cut > 0 and not balanced(head[:cut]):
        cut = head.rfind(" ", 0, cut)
    return (head[:cut] if cut > 0 else head) + " …"


def is_ci(entry):
    return entry.startswith("CI:")


def highlights(section):
    """(the highlights, the entries they were taken from)."""
    written = section.entries("Highlights")
    if written:
        return written[:MAX_HIGHLIGHTS], []
    chosen = [entry for entry in section.entries("Added") if not is_ci(entry)][:AUTO_HIGHLIGHTS]
    for kind in ("Changed", "Fixed"):
        for entry in section.entries(kind):
            if len(chosen) >= MIN_HIGHLIGHTS:
                break
            if not is_ci(entry):
                chosen.append(entry)
    return [shorten(entry) for entry in chosen], chosen


def listed(entries, one, many, most=MAX_LISTED):
    """Markdown bullets, at most `most`, then a line naming how many more there are."""
    lines = [f"- {shorten(entry)}" for entry in entries[:most]]
    rest = len(entries) - most
    if rest > 0:
        lines.append(f"- … and {rest} more {one if rest == 1 else many} in the full changelog.")
    return lines


def anchor(heading):
    """The anchor GitHub gives a Markdown heading."""
    slug = re.sub(r"[^\w\- ]", "", heading.lower())
    return slug.replace(" ", "-")


def package_versions(version):
    """(deb and rpm, Arch) package versions, as packaging/pkg-version.sh makes them."""
    candidate = CANDIDATE.match(version)
    if candidate is None:
        return version, version
    core, pre, _ = candidate.groups()
    return f"{core}~{pre}", f"{core}{pre}"


def install(numbers, version, pubkey):
    """The block "Install / verify"."""
    linux, arch = package_versions(version)
    rows = [
        ("Ubuntu, Debian", f"sudo apt install ./patina_{linux}_amd64.deb"),
        ("Fedora, AlmaLinux, RHEL", f"sudo dnf install ./patina-{linux}-1.x86_64.rpm"),
    ]
    if numbers >= ARCH_PACKAGE_SINCE:
        rows.append(("Arch, CachyOS", f"sudo pacman -U ./patina-{arch}-1-x86_64.pkg.tar.zst"))
    rows.append(("Anywhere (AppImage)", f"chmod +x Patina-{version}-x86_64.AppImage"))
    table = ["| System | Command |", "|---|---|"]
    table += [f"| {system} | `{command}` |" for system, command in rows]
    candidate = CANDIDATE.match(version)
    if candidate is not None:
        # Never signed with the release key, never in the repositories (RELEASING.md section 3).
        return [
            "### Install / verify",
            "",
            f"This is {STAGE_NAMES[candidate.group(3)]}: it is not signed with the release key "
            "and not in the package repositories or the AUR. Take the file for your system from "
            "the artifacts of its CI run (`gh run download <run id> -n packages`); the release "
            f"{candidate.group(1)} updates it.",
            "",
        ] + table + [
            "",
            f"More in the [installation guide](https://github.com/{REPO}#installation).",
        ]
    lines = [
        "### Install / verify",
        "",
        "Download the file for your system below and check its signature with "
        "[minisign](https://jedisct1.github.io/minisign/):",
        "",
        "```bash",
        f"minisign -Vm <file> -P {pubkey}",
        "```",
        "",
    ] + table
    lines += [
        "",
        "Or install from the package repositories for apt, dnf and pacman: they always hold "
        "the newest version, signed with the repository key "
        f"`{REPO_KEY}`, and update Patina with the rest of the system.",
        "",
        "<details><summary>Set up the package repositories</summary>",
        "",
        "Ubuntu 22.04+, Debian 12+:",
        "",
        "```bash",
        "sudo install -d -m 0755 /etc/apt/keyrings",
        f"curl -fsSL {PAGES}/patina-repo.asc | sudo tee /etc/apt/keyrings/patina.asc >/dev/null",
        "sudo tee /etc/apt/sources.list.d/patina.sources >/dev/null <<'EOF'",
        "Types: deb",
        f"URIs: {PAGES}/apt",
        "Suites: stable",
        "Components: main",
        "Architectures: amd64",
        "Signed-By: /etc/apt/keyrings/patina.asc",
        "EOF",
        "sudo apt update && sudo apt install patina",
        "```",
        "",
        "Fedora, AlmaLinux 9+, RHEL (dnf shows the key's fingerprint: compare it):",
        "",
        "```bash",
        "sudo tee /etc/yum.repos.d/patina.repo >/dev/null <<'EOF'",
        "[patina]",
        "name=Patina",
        f"baseurl={PAGES}/rpm",
        "enabled=1",
        "gpgcheck=1",
        "repo_gpgcheck=1",
        f"gpgkey={PAGES}/patina-repo.asc",
        "metadata_expire=1d",
        "EOF",
        "sudo dnf install patina",
        "```",
        "",
        "Arch Linux, CachyOS:",
        "",
        "```bash",
        f"curl -fsSLO {PAGES}/patina-repo.asc",
        "sudo pacman-key --add patina-repo.asc",
        f"sudo pacman-key --lsign-key {REPO_KEY}",
        "printf '\\n[patina]\\nSigLevel = Required\\nServer = "
        f"{PAGES}/arch/$arch\\n' \\",
        "  | sudo tee -a /etc/pacman.conf >/dev/null",
        "sudo pacman -Syu patina",
        "```",
        "",
        "</details>",
        "",
        f"More in the [installation guide](https://github.com/{REPO}#installation).",
    ]
    return lines


NO_PLUGIN_REPO = (
    "**Note:** the official plugin repository is not part of this release (its signing key is "
    "not set up yet). Plugins can still be installed from files and from repositories you add "
    "yourself."
)


def image_line(changelog, release, ref):
    """The Markdown image of the release picture next to `changelog`, or None without one."""
    folder = os.path.join(os.path.dirname(os.path.abspath(changelog)), "assets", "screenshots")
    if not os.path.isfile(os.path.join(folder, f"release-{release}.png")):
        return None
    alt = "screenshot"
    try:
        with open(os.path.join(folder, f"release-{release}.txt"), encoding="utf-8") as file:
            # One line, no brackets: the alt text must not end the image early.
            alt = re.sub(r"[\[\]\s]+", " ", file.readline()).strip() or alt
    except (OSError, UnicodeDecodeError):
        pass
    return (f"![Patina {release}: {alt}](https://raw.githubusercontent.com/{REPO}/{ref}"
            f"/assets/screenshots/release-{release}.png)")


def notes(section, numbers, version, tag, pubkey, plugin_repo=True, image=None):
    """The release notes as Markdown text."""
    lines = []
    for paragraph in section.paragraphs:
        lines += [paragraph, ""]
    if image:
        lines += [image, ""]
    chosen, used = highlights(section)
    lines += ["### Highlights", ""] + [f"- {entry}" for entry in chosen] + [""]
    security = section.entries("Security")
    if security:
        lines += ["### Security", ""] + listed(security, "security entry", "security entries") + [""]
    changes = [entry for kind in ("Removed", "Deprecated", "Changed")
               for entry in section.entries(kind) if entry not in used]
    if changes:
        lines += ["### Notes and changes", ""] + listed(changes, "change", "changes") + [""]
    limits = section.entries("Known limitations")
    if limits:
        lines += ["### Known limitations", ""] + listed(
            limits, "known limitation", "known limitations", MAX_LIMITS) + [""]
    if not plugin_repo:
        lines += [NO_PLUGIN_REPO, ""]
    lines += install(numbers, version, pubkey) + [""]
    counts = ", ".join(f"{len(items)} {kind.lower()}" for kind, items in section.parts.items()
                       if kind != "Highlights")
    ref = tag if numbers >= CHANGELOG_SINCE and not CANDIDATE.match(version) else "main"
    link = f"https://github.com/{REPO}/blob/{ref}/CHANGELOG.md#{anchor(section.heading)}"
    lines.append(f"**Full changelog** ({counts}): [CHANGELOG.md]({link})")
    return "\n".join(lines) + "\n"


def read_pubkey(path):
    """The key line of a minisign public key file."""
    with open(path, encoding="utf-8") as file:
        keys = [line.strip() for line in file if line.strip() and not line.startswith("untrusted")]
    if len(keys) != 1:
        raise ValueError(f"{path}: not a minisign public key file")
    return keys[0]


def main(argv, stdout, stderr):
    plugin_repo = "--no-plugin-repo" not in argv
    argv = [arg for arg in argv if arg != "--no-plugin-repo"]
    if len(argv) not in (2, 3) or parse_version(argv[1]) is None:
        print("Usage: release_notes.py <version> [CHANGELOG.md] [--no-plugin-repo]", file=stderr)
        return 2
    numbers, version = parse_version(argv[1])
    path = argv[2] if len(argv) == 3 else os.path.join(ROOT, "CHANGELOG.md")
    try:
        with open(path, encoding="utf-8") as file:
            sections = parse(file.read())
        pubkey = read_pubkey(PUBKEY_FILE)
    except (OSError, UnicodeDecodeError, ValueError) as err:
        print(f"release_notes.py: {err}", file=stderr)
        return 2
    release = ".".join(str(number) for number in numbers)
    # A pre-release takes its own section; any other version that of its release.
    section = sections.get(version) if CANDIDATE.match(version) else None
    section = section or sections.get(release)
    if section is None:
        print(f"release_notes.py: {path} has no section for version {release} "
              f"(add \"## [{release}] - <date>\" with its entries before tagging)", file=stderr)
        return 1
    if section.count() == 0:
        print(f"release_notes.py: the section for {release} in {path} has no entries",
              file=stderr)
        return 1
    tag = f"v{version}"
    # Like the changelog link: a pre-release's tag may not exist yet.
    ref = "main" if CANDIDATE.match(version) else tag
    image = image_line(path, release, ref)
    stdout.write(notes(section, numbers, version, tag, pubkey, plugin_repo, image))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv, sys.stdout, sys.stderr))
