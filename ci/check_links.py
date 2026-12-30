#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Checks the relative links of a built HTML site (the plugin documentation in CI).

Usage: check_links.py <site dir> [--site-url /path/] [--no-fragments <glob>]... [--may-miss <glob>]...

Every href and src of every .html file below <site dir> that points into the site must name a
file that exists (a folder means its index.html) and must stay inside the site; a #fragment
must be an id (or an <a name>) of the target page. Links with a scheme (https:, mailto:, …)
and protocol-relative links are not checked. A root-relative link (/patina/docs/plugins/x.html)
is checked when it starts with --site-url (the address the site is published at), otherwise it
is a problem. <base href> is followed. --no-fragments skips the fragment check for links on the
pages matching the glob (relative to the site, for example 'api/*' for generated pages).
--may-miss lets a link to a file matching the glob (relative to the site) stay unresolved: rustdoc
links a script for the implementors of a trait that it does not write when there are none.

Prints each problem as "<page>: <link>: <why>". Exit codes: 0 no problem, 1 problems,
2 bad arguments. Python standard library only.
"""

import fnmatch
import html.parser
import os
import posixpath
import sys
import urllib.parse

# Attributes that hold a link, per tag.
LINK_ATTRS = {
    "a": "href",
    "area": "href",
    "link": "href",
    "script": "src",
    "img": "src",
    "iframe": "src",
    "source": "src",
    "embed": "src",
    "audio": "src",
    "video": "src",
    "track": "src",
}


class Page(html.parser.HTMLParser):
    """The ids, the links and the <base href> of one HTML page."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.ids = set()
        self.links = []
        self.base = None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if attrs.get("id"):
            self.ids.add(attrs["id"])
        if tag == "a" and attrs.get("name"):
            self.ids.add(attrs["name"])
        if tag == "base" and attrs.get("href") and self.base is None:
            self.base = attrs["href"]
        name = LINK_ATTRS.get(tag)
        if name and attrs.get(name) is not None:
            self.links.append(attrs[name])

    handle_startendtag = handle_starttag


def read_page(path):
    page = Page()
    with open(path, encoding="utf-8", errors="replace") as file:
        page.feed(file.read())
    page.close()
    return page


def html_files(root):
    """The .html files below root, as site paths ("a/b.html")."""
    found = []
    for folder, dirs, files in os.walk(root):
        dirs.sort()
        for name in sorted(files):
            if name.endswith(".html"):
                full = os.path.join(folder, name)
                found.append(os.path.relpath(full, root).replace(os.sep, "/"))
    return found


def resolve(page, path, base, site_url):
    """The site path a link path points to, or (None, why)."""
    if path.startswith("/"):
        if site_url and path.startswith(site_url):
            return posixpath.normpath(path[len(site_url):] or "."), None
        return None, "points outside the site"
    start = posixpath.dirname(page)
    if base is not None:
        if base.startswith("/"):
            if not (site_url and base.startswith(site_url)):
                return None, "the page's <base> points outside the site"
            start = base[len(site_url):].rstrip("/")
        else:
            start = posixpath.normpath(posixpath.join(start, base.rstrip("/") or "."))
    joined = posixpath.normpath(posixpath.join(start, path)) if path else page
    if joined == ".." or joined.startswith("../"):
        return None, "points outside the site"
    return joined, None


def check(root, site_url=None, no_fragments=(), may_miss=()):
    """The problems of the site in root: a list of (page, link, why)."""
    pages = {}

    def parsed(site_path):
        if site_path not in pages:
            pages[site_path] = read_page(os.path.join(root, site_path))
        return pages[site_path]

    problems = []
    for page in html_files(root):
        info = parsed(page)
        check_fragments = not any(fnmatch.fnmatch(page, glob) for glob in no_fragments)
        for link in info.links:
            link = link.strip()
            if not link or link == "#":
                continue
            parts = urllib.parse.urlsplit(link)
            if parts.scheme or link.startswith("//"):
                continue
            path = urllib.parse.unquote(parts.path)
            fragment = urllib.parse.unquote(parts.fragment)
            if not path and not parts.query:
                target = page  # "#id" on the same page, whatever <base> says
            else:
                target, why = resolve(page, path, info.base, site_url)
                if target is None:
                    problems.append((page, link, why))
                    continue
            full = os.path.join(root, target)
            if target == "." or os.path.isdir(full) or path.endswith("/"):
                target = posixpath.normpath(posixpath.join(target, "index.html"))
                full = os.path.join(root, target)
            if not os.path.isfile(full):
                if not any(fnmatch.fnmatch(target, glob) for glob in may_miss):
                    problems.append((page, link, "no such file"))
                continue
            if fragment and check_fragments and target.endswith(".html"):
                if fragment not in parsed(target).ids:
                    problems.append((page, link, "no such id in " + target))
    return problems


def main(argv, out=sys.stdout, err=sys.stderr):
    args = argv[1:]
    root = None
    site_url = None
    no_fragments = []
    may_miss = []
    while args:
        arg = args.pop(0)
        if arg in ("--site-url", "--no-fragments", "--may-miss"):
            if not args:
                print(f"check_links.py: {arg} needs a value", file=err)
                return 2
            value = args.pop(0)
            if arg == "--site-url":
                site_url = value if value.endswith("/") else value + "/"
            elif arg == "--may-miss":
                may_miss.append(value)
            else:
                no_fragments.append(value)
        elif arg.startswith("-") or root is not None:
            print(__doc__.strip().splitlines()[2], file=err)
            return 2
        else:
            root = arg
    if root is None or not os.path.isdir(root):
        print("check_links.py: the site folder is missing or not a folder", file=err)
        return 2
    pages = html_files(root)
    problems = check(root, site_url, no_fragments, may_miss)
    for page, link, why in problems:
        print(f"{page}: {link}: {why}", file=out)
    print(f"{len(pages)} pages checked, {len(problems)} problem(s).", file=out)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
