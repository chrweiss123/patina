// SPDX-License-Identifier: GPL-3.0-or-later
import { getRelativeLocaleUrl } from 'astro:i18n';

// Every page under pages/[...lang]/ is built twice: "/" (English) and "/de/" (German).
export const paths = () => [{ params: { lang: undefined } }, { params: { lang: 'de' } }];

export function useLang(param) {
  const lang = param === 'de' ? 'de' : 'en';
  return {
    lang,
    t: (en, de) => (lang === 'de' ? de : en),
    url: (path = '') => getRelativeLocaleUrl(lang, path),
  };
}
