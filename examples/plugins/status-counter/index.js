// SPDX-License-Identifier: MIT OR Apache-2.0
// Status counter: an example of plugin API 7 in JavaScript. A status bar item counts, the
// command "Count" adds `step` (a setting) and shows a toast, "Reset" starts again. Built with
// `jco componentize` (see build.sh) against wit/patina-plugin.wit.
//
// The mapping of the WIT types to JavaScript (jco): a record is an object with camelCase keys,
// an enum is its name as a string, a variant is `{ tag, val }`, an option is a value or
// undefined, s64 and u64 are BigInt, a `result` returns its value and throws its error.
import { register, refresh } from 'patina:plugin/docks@7.0.0';
import { get as getSetting } from 'patina:plugin/settings@7.0.0';
import { get as storeGet, set as storeSet } from 'patina:plugin/store@7.0.0';
import { show } from 'patina:plugin/toast@7.0.0';

const COUNT = 'count';

function fail(code, message) {
  // A result's error is thrown as the plain `error` record of the WIT file.
  return { code, message };
}

/** The count lives in the store (every call runs in a fresh instance): ASCII digits. */
function load() {
  const bytes = storeGet(COUNT);
  if (!bytes) return 0;
  const n = Number(String.fromCharCode(...bytes));
  return Number.isSafeInteger(n) && n >= 0 ? n : 0;
}

function save(n) {
  storeSet(COUNT, Uint8Array.from(String(n), (c) => c.charCodeAt(0)));
}

/** The setting `step`, 1 when it is not set or not a whole number. */
function step() {
  const v = getSetting('step');
  return v && v.tag === 'integer' ? Math.max(1, Number(v.val)) : 1;
}

function node(kind, children = [], id = undefined) {
  return {
    id,
    size: {
      width: { tag: 'auto' },
      height: { tag: 'auto' },
      minWidth: undefined,
      maxWidth: undefined,
      minHeight: undefined,
      maxHeight: undefined,
    },
    kind,
    children,
  };
}

export function init() {
  register({
    views: [],
    paneTypes: [],
    barItems: [
      {
        id: 'clicks',
        bar: 'status-bar',
        title: 'bar-clicks',
        applies: '',
        defaultOn: true,
        order: 10,
        content: { tag: 'view', val: 'clicks' },
      },
    ],
    marks: [],
    hovers: [],
    menu: [],
    commands: [
      { id: 'count', title: 'cmd-count', category: 'counter', args: [], applies: '', right: undefined },
      { id: 'reset', title: 'cmd-reset', category: 'counter', args: [], applies: '', right: undefined },
    ],
    bindings: [{ chord: 'ctrl+alt+k', command: 'count', args: [], applies: '' }],
    settings: [
      {
        id: 'general',
        title: 'settings-general',
        settings: [
          {
            key: 'step',
            title: 'setting-step',
            help: 'setting-step-help',
            kind: { tag: 'integer', val: [1n, 10n, 1n] },
            default: { tag: 'integer', val: 1n },
            applies: '',
            restart: false,
          },
        ],
      },
    ],
  });
}

export function onEvent(_event) {}

export function onCommand(id, _args) {
  if (id === 'count') {
    const n = load() + step();
    save(n);
    show('info', `Counted: ${n}`);
  } else if (id === 'reset') {
    save(0);
    show('info', 'Counter reset');
  } else {
    throw fail('not-found', 'unknown command');
  }
  refresh('status-counter.clicks');
}

export function onUi(_view, _event) {}

export function view(id, _size) {
  if (id !== 'clicks') throw fail('not-found', 'unknown view');
  const badge = node({
    tag: 'badge',
    val: { text: `Count ${load()}`, color: 'accent' },
  });
  return { tag: 'full', val: { nodes: [badge], root: 0 } };
}

export function pane(_kind, _pane, _size) {
  return { tag: 'unchanged' };
}

export function marks(_text) {
  return [];
}

export function hover(_id, _ctx) {
  throw fail('not-found', 'no hover cards');
}

export function settingsChanged(_key, _value) {}
