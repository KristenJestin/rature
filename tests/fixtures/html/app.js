'use strict';
// An invented seed shop's back office, rebuilt by innerHTML at each click, as many prototypes
// are: a side menu, a top bar, a table of lots, a panel of notes, icons inline.

const ICONS = {
  home: '<path d="M3 11l9-7 9 7"/><path d="M5 10v10h14V10"/>',
  box: '<rect x="3" y="7" width="18" height="13" rx="2"/><path d="M3 7l9-4 9 4"/>',
  leaf: '<path d="M5 19c0-8 6-14 14-14 0 8-6 14-14 14z"/><path d="M5 19l7-7"/>',
  truck: '<rect x="2" y="7" width="12" height="9"/><path d="M14 10h4l3 3v3h-7"/><circle cx="7" cy="18" r="2"/><circle cx="17" cy="18" r="2"/>',
  bell: '<path d="M6 16V11a6 6 0 0112 0v5l2 2H4z"/><path d="M10 20a2 2 0 004 0"/>',
  user: '<circle cx="12" cy="8" r="4"/><path d="M4 21c1-4 4-6 8-6s7 2 8 6"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2"/>',
  plus: '<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>',
  pencil: '<path d="M4 20l4-1 11-11-3-3L5 16z"/>',
  check: '<polyline points="4 12 10 18 20 6"/>',
};
const ic = (name) => `<svg class="i" viewBox="0 0 24 24">${ICONS[name] || ''}</svg>`;

const VIEWS = [['stock', 'box', 'Stock'], ['orders', 'truck', 'Orders'], ['beds', 'leaf', 'Beds'],
  ['team', 'user', 'Team'], ['home', 'home', 'Overview'], ['settings', 'gear', 'Settings']];
const NAMES = ['Runner bean', 'Sugar snap', 'Black krim', 'Lemon cucumber', 'Purple basil', 'Sweet pepper',
  'Golden beet', 'Rainbow chard', 'Red kale', 'Butter lettuce'];

const S = {
  view: 'stock',
  panel: false,
  hl: -1,
  tick: 0,
  lots: Array.from({ length: 36 }, (_, i) => ({ name: NAMES[i % NAMES.length] + ' ' + (i + 1), qty: (i * 7) % 23 + 1, done: i % 5 === 0 })),
  notes: ['Frost on Tuesday night', 'Seed delivery at 9', 'Bed 4 needs water', 'Order 112 is late'],
};
const $ = (id) => document.getElementById(id);

function renderSide() {
  $('side').innerHTML = VIEWS.map(([v, icon, label]) =>
    `<a data-a="go" data-v="${v}" class="${S.view === v ? 'on' : ''}">${ic(icon)}<span>${label}</span></a>`).join('');
}
function renderTop() {
  $('top').innerHTML = `<span class="grow">${VIEWS.find((v) => v[0] === S.view)[2]}</span>
    <button class="btn" data-a="add">${ic('plus')} New lot</button>
    <button class="btn pri" data-a="ship">${ic('truck')} Ship</button>
    <button class="btn bell ${S.panel ? 'on' : ''}" data-a="bell">${ic('bell')}<span class="dot"></span></button>`;
}
function renderContent() {
  const rows = S.lots.map((l, i) => `<tr class="row ${S.hl === i ? 'hl' : ''}" data-a="pick" data-v="${i}">
      <td><span class="cell">${ic(l.done ? 'check' : 'leaf')}${l.name}</span></td>
      <td>${l.qty}</td>
      <td><button class="btn" data-a="edit" data-v="${i}">${ic('pencil')}</button></td></tr>`).join('');
  $('content').innerHTML = `<h1>${VIEWS.find((v) => v[0] === S.view)[2]}</h1>
    <table><thead><tr><th>Lot</th><th>Qty</th><th></th></tr></thead><tbody>${rows}</tbody></table>
    <div id="panel" ${S.panel ? '' : 'hidden'} data-stop>${S.notes.map((n) => `<div class="note">${ic('bell')}<span>${n}</span></div>`).join('')}</div>`;
}
function render() { renderSide(); renderTop(); renderContent(); }

const ACTIONS = {
  go(el) { S.view = el.dataset.v; },
  bell() { S.panel = !S.panel; },
  pick(el) { S.hl = Number(el.dataset.v); },
  add() { S.lots.unshift({ name: 'New lot', qty: 1, done: false }); },
  edit(el) { S.lots[Number(el.dataset.v)].done = !S.lots[Number(el.dataset.v)].done; },
  ship() { S.notes.unshift('Shipped at ' + new Date().toLocaleTimeString('en-GB')); },
};
document.addEventListener('click', (ev) => {
  const el = ev.target.closest('[data-a]');
  if (el && ACTIONS[el.dataset.a]) { ACTIONS[el.dataset.a](el); render(); return; }
  if (!ev.target.closest('[data-stop]') && S.panel) { S.panel = false; render(); }
});
document.addEventListener('keydown', (ev) => { if (ev.key === 'Escape' && S.panel) { S.panel = false; render(); } });
// A poll each second that rarely changes anything, as a badge refreshed every 30 s.
setInterval(() => { S.tick++; if (S.tick % 30 === 0) render(); }, 1000);
render();
