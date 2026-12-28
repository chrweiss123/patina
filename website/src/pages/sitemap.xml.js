// SPDX-License-Identifier: GPL-3.0-or-later
// Every built page, taken from the page files, so a new page cannot be forgotten.
const files = Object.keys(import.meta.glob(['./**/*.astro', '!./404.astro']));

export function GET({ site }) {
  const paths = files.flatMap((file) => {
    const path = file.replace(/^\.\//, '').replace(/(^|\/)index\.astro$|\.astro$/, '$1').replace(/([^/])$/, '$1/');
    return path.startsWith('[...lang]/') ? ['', 'de/'].map((l) => path.replace('[...lang]/', l)) : [path];
  });
  const urls = paths.sort().map((p) => `  <url><loc>${new URL(p, site)}</loc></url>`);
  return new Response(`<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.join('\n')}\n</urlset>\n`);
}
