// SPDX-License-Identifier: GPL-3.0-or-later
// Plays the three demo scenes. Without JavaScript the first scene stands complete.
const demo = document.querySelector('[data-demo]');
const scenes = demo.querySelectorAll('[data-scene]');
const tabs = demo.querySelectorAll('[data-tab]');
const pause = demo.querySelector('[data-pause]');
const badge = demo.querySelector('[data-badge-out]');
const still = matchMedia('(prefers-reduced-motion: reduce)');
let scene = 0;
let step = 0;
let paused = false;
let timer;

function draw() {
  scenes.forEach((el, i) => (el.hidden = i !== scene));
  tabs.forEach((el, i) => el.setAttribute('aria-pressed', String(i === scene)));
  badge.textContent = tabs[scene].dataset.badge;
  for (const el of scenes[scene].querySelectorAll('[data-step]'))
    el.classList.toggle('pending', Number(el.dataset.step) > step);
}

function run() {
  clearInterval(timer);
  pause.hidden = still.matches;
  if (still.matches) step = Infinity;
  else if (!paused)
    timer = setInterval(() => {
      if (++step > 11) {
        step = 0;
        scene = (scene + 1) % scenes.length;
      }
      draw();
    }, 650);
  draw();
}

tabs.forEach((el, i) =>
  el.addEventListener('click', () => {
    scene = i;
    step = paused || still.matches ? Infinity : 0;
    run();
  }),
);
pause.addEventListener('click', () => {
  paused = !paused;
  pause.setAttribute('aria-pressed', String(paused));
  demo.classList.toggle('paused', paused);
  run();
});
still.addEventListener('change', () => {
  step = 0;
  run();
});
run();
