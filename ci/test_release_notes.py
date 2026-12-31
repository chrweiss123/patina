# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of ci/release_notes.py: python3 -I -m unittest discover -s ci (standard library only)."""

import io
import os
import re
import shutil
import tempfile
import unittest

import release_notes

HERE = os.path.dirname(os.path.abspath(__file__))
EXAMPLE = os.path.join(HERE, "testdata", "CHANGELOG.example.md")
ROOT = os.path.dirname(HERE)
PUBLISHED = ["0.2.0", "0.2.1", "0.4.0", "0.5.1", "0.6.0", "0.6.1", "0.7.0", "0.7.1", "0.8.0",
             "0.8.1", "0.9.0", "0.10.0", "0.11.0", "0.12.0", "0.13.0"]


def run(version, path=EXAMPLE, *flags):
    out, err = io.StringIO(), io.StringIO()
    code = release_notes.main(["release_notes.py", version, path, *flags], out, err)
    return code, out.getvalue(), err.getvalue()


def part(notes, heading):
    """The bullets below a "### heading", None without that heading."""
    match = re.search(rf"^### {re.escape(heading)}\n\n((?:- .*\n)+)", notes, re.M)
    return [line[2:] for line in match.group(1).splitlines()] if match else None


class Notes(unittest.TestCase):
    def test_a_section_without_highlights_takes_them_from_added(self):
        code, notes, err = run("1.1.0")
        self.assertEqual((code, err), (0, ""))
        highlights = part(notes, "Highlights")
        # The first five entries of Added without the CI one, each cut to its first sentence.
        self.assertEqual(highlights[0], "Rules: when something happens, Patina does one thing.")
        self.assertEqual(highlights[1], "Placeholders such as `{{host}}` and `{{g1}}` … `{{g9}}` "
                         "(e.g. for a host name) can be used in commands.")
        self.assertTrue(highlights[2].startswith("A very long entry that goes on"))
        self.assertTrue(highlights[2].endswith(" …"))
        self.assertLessEqual(len(highlights[2]), release_notes.MAX_CHARS + 2)
        self.assertEqual(highlights[3:], ["Fourth entry.", "Fifth entry."])
        self.assertNotIn("fuzz", notes)
        self.assertNotIn("Sixth entry", notes)
        # Nothing to say about security or changes: no empty headings.
        self.assertIsNone(part(notes, "Security"))
        self.assertNotIn("### Security", notes)
        self.assertNotIn("### Notes and changes", notes)
        self.assertIn("**Full changelog** (7 added, 1 fixed): [CHANGELOG.md]("
                      "https://github.com/chrweiss123/patina/blob/v1.1.0/CHANGELOG.md"
                      "#110---2030-01-15)", notes)

    def test_written_highlights_security_and_changes(self):
        code, notes, _ = run("v2.0.0")
        self.assertEqual(code, 0)
        self.assertTrue(notes.startswith("The first release with the new engine.\n\n### Highlights"))
        self.assertEqual(part(notes, "Highlights"), [
            "A new engine: everything is faster.",
            "Widgets with **bold** names and `code`.",
            "Old settings are read and converted.",
        ])
        security = part(notes, "Security")
        self.assertEqual(security[0], "Security one: details after the colon are left out.")
        self.assertEqual(len(security), release_notes.MAX_LISTED + 1)
        self.assertEqual(security[-1], "… and 1 more security entry in the full changelog.")
        self.assertEqual(part(notes, "Notes and changes"), [
            "The old engine.",
            "Settings live in `settings.toml` now; the old file is converted once.",
        ])
        self.assertEqual(part(notes, "Known limitations"),
                         ["Limit one: the rest is left out.", "Limit two."])
        # The order: highlights, security, changes, limitations, install, link.
        order = [notes.index(text) for text in ("### Highlights", "### Security",
                                                 "### Notes and changes", "### Known limitations",
                                                 "### Install / verify", "**Full changelog**")]
        self.assertEqual(order, sorted(order))
        # Highlights are not counted as entries.
        self.assertIn("(2 added, 1 changed, 1 removed, 9 security, 2 known limitations)", notes)

    def test_a_small_section_tops_up_its_highlights(self):
        code, notes, _ = run("1.0.1")
        self.assertEqual(code, 0)
        self.assertEqual(part(notes, "Highlights"), ["The window opens again on small screens."])
        code, notes, _ = run("0.5.0")
        self.assertEqual(code, 0)
        self.assertEqual(part(notes, "Highlights"), ["The first version.", "A second thing."])
        self.assertIn("#050---2029-12-24)", notes)

    def test_install_block(self):
        code, notes, _ = run("1.1.0")
        key = release_notes.read_pubkey(release_notes.PUBKEY_FILE)
        self.assertIn(f"minisign -Vm <file> -P {key}\n", notes)
        self.assertIn("`sudo apt install ./patina_1.1.0_amd64.deb`", notes)
        self.assertIn("`sudo dnf install ./patina-1.1.0-1.x86_64.rpm`", notes)
        self.assertIn("`sudo pacman -U ./patina-1.1.0-1-x86_64.pkg.tar.zst`", notes)
        self.assertIn("sudo apt update && sudo apt install patina\n", notes)
        self.assertIn("sudo dnf install patina\n", notes)
        self.assertIn("sudo pacman -Syu patina\n", notes)
        self.assertIn(f"sudo pacman-key --lsign-key {release_notes.REPO_KEY}\n", notes)
        self.assertEqual(notes.count("```") % 2, 0)
        self.assertEqual(notes.count("<details>"), notes.count("</details>"))
        # Releases before 0.8.0 had no Arch package.
        code, notes, _ = run("0.5.0")
        self.assertNotIn("pacman -U", notes)
        self.assertIn("`sudo apt install ./patina_0.5.0_amd64.deb`", notes)

    def test_a_pre_release_uses_the_section_of_its_release(self):
        code, notes, _ = run("v2.0.0-rc1")
        self.assertEqual(code, 0)
        self.assertIn("A new engine", notes)
        self.assertIn("/blob/v2.0.0-rc1/CHANGELOG.md#200---2030-02-01)", notes)
        self.assertIn("patina_2.0.0-rc1_amd64.deb", notes)

    def test_a_release_candidate_names_its_packages_and_its_artifacts(self):
        code, notes, err = run("v2.0.0-rc.1")
        self.assertEqual((code, err), (0, ""))
        self.assertIn("A new engine", notes)
        # The package versions of packaging/pkg-version.sh; tarball and AppImage keep the "-".
        self.assertIn("`sudo apt install ./patina_2.0.0~rc.1_amd64.deb`", notes)
        self.assertIn("`sudo dnf install ./patina-2.0.0~rc.1-1.x86_64.rpm`", notes)
        self.assertIn("`sudo pacman -U ./patina-2.0.0rc.1-1-x86_64.pkg.tar.zst`", notes)
        self.assertIn("Patina-2.0.0-rc.1-x86_64.AppImage", notes)
        # Never signed with the release key, never in the repositories, never tagged.
        self.assertIn("gh run download <run id> -n packages", notes)
        self.assertIn("the release 2.0.0 updates it", notes)
        self.assertNotIn("minisign -Vm", notes)
        self.assertNotIn("package repositories for apt", notes)
        self.assertNotIn("<details>", notes)
        self.assertIn("/blob/main/CHANGELOG.md#200---2030-02-01)", notes)
        self.assertEqual(notes.count("```") % 2, 0)

    def test_a_release_candidate_takes_its_own_section(self):
        # 2.0.0-rc.2 has a section of its own, without highlights: they come from Fixed.
        code, notes, err = run("v2.0.0-rc.2")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(part(notes, "Highlights"), ["A candidate fix without highlights."])
        self.assertNotIn("A new engine", notes)
        self.assertIn("`sudo apt install ./patina_2.0.0~rc.2_amd64.deb`", notes)
        self.assertIn("/blob/main/CHANGELOG.md#200-rc2---2030-01-25)", notes)
        self.assertIn("(1 fixed)", notes)
        # The release itself keeps its own section.
        code, notes, _ = run("2.0.0")
        self.assertIn("A new engine", notes)
        self.assertNotIn("A candidate fix", notes)

    def test_an_alpha_or_beta_is_a_pre_release_too(self):
        # 2.0.0-alpha.1 has a section of its own.
        code, notes, err = run("v2.0.0-alpha.1")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(part(notes, "Highlights"), ["An early look at the new engine."])
        self.assertNotIn("A new engine", notes)
        self.assertIn("This is an alpha version: it is not signed with the release key", notes)
        self.assertIn("`sudo apt install ./patina_2.0.0~alpha.1_amd64.deb`", notes)
        self.assertIn("`sudo dnf install ./patina-2.0.0~alpha.1-1.x86_64.rpm`", notes)
        self.assertIn("`sudo pacman -U ./patina-2.0.0alpha.1-1-x86_64.pkg.tar.zst`", notes)
        self.assertIn("Patina-2.0.0-alpha.1-x86_64.AppImage", notes)
        self.assertIn("gh run download <run id> -n packages", notes)
        self.assertIn("the release 2.0.0 updates it", notes)
        self.assertNotIn("minisign -Vm", notes)
        self.assertNotIn("<details>", notes)
        self.assertIn("/blob/main/CHANGELOG.md#200-alpha1---2030-01-20)", notes)
        # A beta without a section of its own takes that of its release, as a pre-release.
        code, notes, err = run("2.0.0-beta.2")
        self.assertEqual((code, err), (0, ""))
        self.assertIn("A new engine", notes)
        self.assertIn("This is a beta version:", notes)
        self.assertIn("`sudo apt install ./patina_2.0.0~beta.2_amd64.deb`", notes)
        self.assertIn("/blob/main/CHANGELOG.md#200---2030-02-01)", notes)
        self.assertIn("This is a release candidate:", run("2.0.0-rc.2")[1])
        # The package versions sort as pkg-version.sh makes them.
        self.assertEqual(release_notes.package_versions("2.0.0-alpha.1"),
                         ("2.0.0~alpha.1", "2.0.0alpha.1"))
        self.assertEqual(release_notes.package_versions("2.0.0-beta.3"),
                         ("2.0.0~beta.3", "2.0.0beta.3"))
        # Other suffixes are no pre-release of this kind: the release's packages and section.
        for version in ("2.0.0-alpha1", "2.0.0-gamma.1", "2.0.0-Alpha.1"):
            self.assertIsNone(release_notes.CANDIDATE.match(version), version)

    def test_a_release_without_the_plugin_repository_says_so_once(self):
        _, with_repo, _ = run("1.1.0")
        code, notes, err = run("1.1.0", EXAMPLE, "--no-plugin-repo")
        self.assertEqual((code, err), (0, ""))
        self.assertNotIn("plugin repository", with_repo)
        self.assertEqual(notes.count("official plugin repository is not part of this release"), 1)
        # Before the install block; nothing else changes.
        self.assertLess(notes.index("official plugin repository"), notes.index("### Install"))
        self.assertEqual(notes.replace(release_notes.NO_PLUGIN_REPO + "\n\n", ""), with_repo)

    def test_a_release_picture_next_to_the_changelog_is_shown_below_the_paragraphs(self):
        with tempfile.TemporaryDirectory() as tmp:
            changelog = os.path.join(tmp, "CHANGELOG.md")
            shutil.copy(EXAMPLE, changelog)
            _, without, _ = run("2.0.0", changelog)
            self.assertNotIn("![", without)
            folder = os.path.join(tmp, "assets", "screenshots")
            os.makedirs(folder)
            with open(os.path.join(folder, "release-2.0.0.png"), "wb") as file:
                file.write(b"\x89PNG")
            # A picture of another version does not count.
            with open(os.path.join(folder, "release-1.1.0.png"), "wb") as file:
                file.write(b"\x89PNG")
            url = ("https://raw.githubusercontent.com/chrweiss123/patina/{}"
                   "/assets/screenshots/release-2.0.0.png")
            code, notes, err = run("2.0.0", changelog)
            self.assertEqual((code, err), (0, ""))
            image = f"![Patina 2.0.0: screenshot]({url.format('v2.0.0')})"
            self.assertTrue(notes.startswith(
                f"The first release with the new engine.\n\n{image}\n\n### Highlights"), notes)
            self.assertEqual(notes.replace(image + "\n\n", ""), without)
            # The alt text is the first line of the .txt beside it, on one line without brackets.
            with open(os.path.join(folder, "release-2.0.0.txt"), "w", encoding="utf-8") as file:
                file.write("The [vault]  page\nsecond line\n")
            _, notes, _ = run("v2.0.0", changelog)
            self.assertIn(f"![Patina 2.0.0: The vault page]({url.format('v2.0.0')})", notes)
            # A release candidate takes the picture of its release, from main.
            _, notes, _ = run("2.0.0-rc.1", changelog)
            self.assertIn(f"![Patina 2.0.0: The vault page]({url.format('main')})", notes)

    def test_a_missing_section_is_an_error(self):
        for version in ("3.0.0", "v1.0.0", "1.2.0-rc1"):
            code, notes, err = run(version)
            self.assertEqual((code, notes), (1, ""), version)
            self.assertIn("has no section for version", err)
        # [Unreleased] is never a release.
        code, notes, err = run("0.0.0")
        self.assertEqual(code, 1)

    def test_bad_arguments(self):
        for argv in (["release_notes.py"], ["release_notes.py", "1.0"],
                     ["release_notes.py", "x1.0.0"], ["release_notes.py", "1.0.0", "a", "b"]):
            out, err = io.StringIO(), io.StringIO()
            self.assertEqual(release_notes.main(argv, out, err), 2, argv)
            self.assertEqual(out.getvalue(), "")
        code, notes, err = run("1.0.0", os.path.join(HERE, "testdata", "missing.md"))
        self.assertEqual((code, notes), (2, ""))


class Shorten(unittest.TestCase):
    def test_first_sentence(self):
        first = release_notes.first_sentence
        self.assertEqual(first("One. Two."), "One.")
        self.assertEqual(first("Uses `a.b. C` here. Next."), "Uses `a.b. C` here.")
        self.assertEqual(first("Opens (at most 16. Really) windows. Next."),
                         "Opens (at most 16. Really) windows.")
        self.assertEqual(first("VPNs (e.g. Cisco AnyConnect) work. Next."),
                         "VPNs (e.g. Cisco AnyConnect) work.")
        self.assertEqual(first("Version 0.5.0 and file.txt stay whole."),
                         "Version 0.5.0 and file.txt stay whole.")
        self.assertEqual(first("No end"), "No end")

    def test_long_sentences_are_cut_at_a_clause(self):
        shorten = release_notes.shorten
        long = "Placeholders are refused where quotes do not protect a value: " + "x, " * 80 + "y."
        self.assertEqual(shorten(long), "Placeholders are refused where quotes do not protect a value.")
        # Never inside brackets, quotes or code.
        text = "The thing is shown in a box (" + "a: b, " * 40 + ") and more, " + "z " * 60 + "end."
        cut = shorten(text)
        self.assertTrue(cut.endswith(" …"), cut)
        self.assertTrue(release_notes.balanced(cut[:-2]), cut)
        self.assertLessEqual(len(cut), release_notes.MAX_CHARS + 2)


class RealChangelog(unittest.TestCase):
    """CHANGELOG.md of the repository: every release gets readable notes."""

    def test_every_published_release_has_notes(self):
        path = os.path.join(ROOT, "CHANGELOG.md")
        with open(path, encoding="utf-8") as file:
            versions = list(release_notes.parse(file.read()))
        for version in PUBLISHED:
            self.assertIn(version, versions)
        for version in versions:
            with self.subTest(version=version):
                code, notes, err = run(version, path)
                self.assertEqual((code, err), (0, ""))
                highlights = part(notes, "Highlights")
                self.assertTrue(1 <= len(highlights) <= release_notes.MAX_HIGHLIGHTS)
                for line in highlights + (part(notes, "Security") or []):
                    self.assertLessEqual(len(line), 240, line)
                    self.assertTrue(release_notes.balanced(line), line)
                self.assertEqual(notes.count("```") % 2, 0)
                numbers = release_notes.parse_version(version)[0]
                # Release candidates link to main (RELEASING.md section 3).
                tagged = (numbers >= release_notes.CHANGELOG_SINCE
                          and not release_notes.CANDIDATE.match(version))
                ref = f"v{version}" if tagged else "main"
                self.assertIn(f"/blob/{ref}/CHANGELOG.md#", notes)

    def test_a_release_whose_tag_has_no_changelog_links_to_main(self):
        path = os.path.join(ROOT, "CHANGELOG.md")
        code, notes, _ = run("0.5.1", path)
        self.assertEqual(code, 0)
        self.assertIn("/blob/main/CHANGELOG.md#051---", notes)
        code, notes, _ = run("0.6.0", path)
        self.assertEqual(code, 0)
        self.assertIn("/blob/v0.6.0/CHANGELOG.md#060---", notes)

    def test_keys_agree_with_security_md(self):
        with open(os.path.join(ROOT, "SECURITY.md"), encoding="utf-8") as file:
            security = file.read()
        self.assertIn(release_notes.read_pubkey(release_notes.PUBKEY_FILE), security)
        self.assertIn(release_notes.REPO_KEY, security)


if __name__ == "__main__":
    unittest.main()
