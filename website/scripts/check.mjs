// SPDX-License-Identifier: GPL-3.0-or-later
// Checks the built site: internal links and anchors resolve, nothing is loaded from another
// server and nothing is inline, so the strict CSP of DEPLOY.md holds.
import { readFileSync, readdirSync, existsSync, statSync } from 'node:fs';
import { join } from 'node:path';

const dist = new URL('../dist/', import.meta.url).pathname;
const SITE = 'https://patina-cli.eu';
const files = readdirSync(dist, { recursive: true }).filter((f) => statSync(join(dist, f)).isFile());
const read = (f) => readFileSync(join(dist, f), 'utf8');
const pages = new Map(files.filter((f) => f.endsWith('.html')).map((f) => [f, read(f)]));
const errors = [];
let links = 0;

for (const [file, html] of pages) {
  const fail = (what) => errors.push(`${file}: ${what}`);
  const base = `${SITE}/${file.replace(/index\.html$/, '')}`;
  for (const [tag, name] of html.matchAll(/<([a-z][a-z0-9-]*)\b[^>]*>/g)) {
    if (name === 'style' || /\sstyle=/.test(tag)) fail(`inline style: ${tag}`);
    if (/\son[a-z]+=/.test(tag)) fail(`inline handler: ${tag}`);
    if (name === 'script' && !/\ssrc=/.test(tag)) fail(`inline script: ${tag}`);
    const ref = tag.match(/\s(?:href|src)="([^"]*)"/)?.[1];
    if (ref === undefined) continue;
    const url = new URL(ref.replaceAll('&amp;', '&'), base);
    const loads = name !== 'a' && !(name === 'link' && /rel="(canonical|alternate)"/.test(tag));
    if (url.origin !== SITE) {
      if (loads) fail(`external resource: ${ref}`);
      continue;
    }
    links++;
    const path = decodeURIComponent(url.pathname).slice(1);
    const target = path === '' || path.endsWith('/') ? `${path}index.html` : path;
    if (!existsSync(join(dist, target))) fail(`broken link: ${ref}`);
    else if (url.hash && !pages.get(target)?.includes(`id="${decodeURIComponent(url.hash.slice(1))}"`)) fail(`missing anchor: ${ref}`);
  }
}
for (const f of files.filter((f) => f.endsWith('.css')))
  if (/url\(\s*["']?(https?:|\/\/|data:)/.test(read(f))) errors.push(`${f}: url() outside the site`);
for (const f of files.filter((f) => f.endsWith('.js')))
  if (/https?:\/\/|fetch\(|XMLHttpRequest|sendBeacon|WebSocket|document\.cookie|localStorage/.test(read(f)))
    errors.push(`${f}: script talks to the network or stores data`);

if (errors.length) {
  console.error(errors.join('\n'));
  process.exit(1);
}
console.log(`ok: ${pages.size} pages, ${links} internal links, no external resources, nothing inline`);
