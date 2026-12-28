# patina-cli.eu

The project website: [Astro](https://astro.build), static output, English (`/`) and German (`/de/`).
Node 22.12 or newer.

```sh
npm ci --ignore-scripts
npm run dev      # local server
npm run build    # into dist/
npm run check    # links, no external requests, nothing inline
```

- A page in `src/pages/[...lang]/` is built in both languages; texts stand side by side as
  `t('English', 'Deutsch')`. Imprint and privacy page are German only.
- Version, install commands, keys, changelog and roadmap come from the repository files at build
  time (`src/lib/repo.js`). If one of them changes shape, the build fails.
- No inline styles or scripts: the server sends a strict CSP ([DEPLOY.md](DEPLOY.md)).
- Screenshots are placeholders (`src/components/Shot.astro`).
- `public/og.png` is a fixed 1200×630 picture.
