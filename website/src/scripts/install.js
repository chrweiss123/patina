// SPDX-License-Identifier: GPL-3.0-or-later
// System tabs and copy buttons of the install assistant.
for (const root of document.querySelectorAll('[data-install]')) {
  const tabs = root.querySelectorAll('[data-tab]');
  const status = root.querySelector('[data-status]');
  tabs.forEach((tab) =>
    tab.addEventListener('click', () => {
      tabs.forEach((el) => el.setAttribute('aria-pressed', String(el === tab)));
      for (const panel of root.querySelectorAll('[data-panel]')) panel.hidden = panel.dataset.panel !== tab.dataset.tab;
    }),
  );
  for (const button of root.querySelectorAll('[data-copy]')) {
    const label = button.textContent;
    button.addEventListener('click', async () => {
      const code = button.closest('[data-panel]').querySelector('pre code').textContent;
      let text = button.dataset.done;
      try {
        await navigator.clipboard.writeText(code);
      } catch {
        text = button.dataset.fail;
      }
      button.textContent = status.textContent = text;
      setTimeout(() => {
        button.textContent = label;
        status.textContent = '';
      }, 1600);
    });
  }
}
