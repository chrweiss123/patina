// SPDX-License-Identifier: GPL-3.0-or-later
// Facts taken from the repository at build time, so they cannot drift. A missing one fails the build.
import readme from '../../../README.md?raw';
import changelog from '../../../CHANGELOG.md?raw';
import roadmap from '../../../ROADMAP.md?raw';
import minisign from '../../../assets/minisign.pub?raw';

export const REPO = 'https://github.com/chrweiss123/patina';
export const docs = (file) => `${REPO}/blob/main/docs/${file}`;
export const HANDBOOK = 'https://chrweiss123.github.io/patina/docs/';
export const PLUGIN_BOOK = 'https://chrweiss123.github.io/patina/docs/plugins/';

function need(match, what) {
  if (!match) throw new Error(`website: ${what} not found in the repository files`);
  return match;
}

/** Newest release in the changelog, pre-releases left out. */
export const version = need(changelog.match(/^## \[(\d+\.\d+\.\d+)\] - /m), 'release version')[1];
export const pubkey = need(minisign.trim().split('\n')[1], 'minisign public key');
export const fingerprint = need(readme.match(/^(?:[0-9A-F]{4} +){9}[0-9A-F]{4}$/m), 'repository key fingerprint')[0];

/** The commands of one package repository, from the README. */
function block(name) {
  const re = new RegExp(`<summary>[^<]*\\(${name}\\)</summary>\\s*\`\`\`bash\\n([\\s\\S]*?)\`\`\``);
  return need(readme.match(re), `${name} install commands`)[1].trimEnd();
}

const appimage = `Patina-${version}-x86_64.AppImage`;
const release = `${REPO}/releases/download/v${version}`;

export const installs = [
  { id: 'arch', label: 'Arch / CachyOS', code: block('pacman') },
  { id: 'deb', label: 'Debian / Ubuntu', code: block('apt') },
  { id: 'rpm', label: 'Fedora / Alma', code: block('dnf') },
  {
    id: 'appimage',
    label: 'AppImage',
    code: [
      `curl -fLO ${release}/${appimage}`,
      `curl -fLO ${release}/${appimage}.minisig`,
      `minisign -Vm ${appimage} -P ${pubkey}`,
      `chmod +x ${appimage}`,
      `./${appimage}`,
    ].join('\n'),
  },
];

/** True if ROADMAP.md has a section for this version; keeps the teaser in step with it. */
export const onRoadmap = (v) => new RegExp(`^## ${v.replace('.', '\\.')}\\b`, 'm').test(roadmap);

/** Links in the repository's Markdown files are relative to the repository root. */
export const repoLinks = (html) => html.replace(/href="(?!https?:|mailto:|#)/g, `href="${REPO}/blob/main/`);
