// SPDX-License-Identifier: GPL-3.0-or-later
import { defineConfig } from 'astro/config';

export default defineConfig({
  site: 'https://patina-cli.eu',
  trailingSlash: 'always',
  i18n: { defaultLocale: 'en', locales: ['en', 'de'] },
  // Strict CSP: nothing inline, so no inlined styles, scripts, data: URIs or highlighter styles.
  build: { inlineStylesheets: 'never' },
  markdown: { syntaxHighlight: false },
  devToolbar: { enabled: false },
  // The pages read README, CHANGELOG and ROADMAP from the repository root.
  vite: { build: { assetsInlineLimit: 0 }, server: { fs: { allow: ['..'] } } },
});
