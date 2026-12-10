'use strict';

// An invented seed-swap page: a list built at load, a panel shown by a class, timers, and icons
// drawn as SVG through innerHTML.
(function () {
  const seeds = ['Runner bean', 'Butternut squash', 'Purple basil'];
  const more = ['Yellow courgette', 'Sweet pea', 'Chard'];

  const icons = {
    leaf: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 20c8 0 16-6 16-16C10 4 4 10 4 20z"/><path d="M4 20l8-8"/></svg>',
    check: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3"><polyline points="4 12 10 18 20 6"/></svg>',
    sun: '<svg class="warm" viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="7"/></svg>',
    dot: '<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="9"/></svg>',
    box: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="4" y="4" width="16" height="16" rx="3"/></svg>',
  };
  // Lucide's way: no paint of their own, a class gives them their stroke.
  const ring = '<circle cx="12" cy="12" r="9"/><polyline points="8 12 11 15 16 9"/>';
  const plain = '<path d="M5 12h14"/><rect x="4" y="4" width="16" height="16" rx="2"/>';

  const list = document.getElementById('list');
  const panel = document.getElementById('panel');
  const status = document.getElementById('status');
  const ticks = document.getElementById('ticks');

  function addSeed(name) {
    const item = document.createElement('li');
    item.textContent = name;
    item.addEventListener('click', function () {
      item.classList.toggle('picked');
    });
    list.appendChild(item);
  }

  seeds.forEach(addSeed);

  document.getElementById('icons').innerHTML =
    icons.leaf + icons.check + icons.sun + icons.box + icons.dot;
  document.getElementById('classed').innerHTML =
    '<svg class="i" viewBox="0 0 24 24">' + ring + '</svg>' +
    '<svg class="i small" viewBox="0 0 24 24">' + plain + '</svg>';

  const meeting = new Date(2026, 11, 4, 9, 0);
  document.getElementById('when').textContent =
    meeting.toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'long' }) +
    ' · ' + meeting.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
  document.querySelector('#add').insertAdjacentHTML('afterbegin', icons.leaf);
  document.querySelector('#toggle').insertAdjacentHTML('afterbegin', icons.box);

  document.getElementById('toggle').addEventListener('click', function () {
    panel.classList.toggle('open');
  });
  document.getElementById('add').addEventListener('click', function () {
    const next = more.shift();
    if (next) addSeed(next);
  });

  setTimeout(function () {
    status.textContent = 'Ready: ' + list.children.length + ' seeds';
  }, 50);

  let count = 0;
  const timer = setInterval(function () {
    count += 1;
    ticks.textContent = String(count);
    if (count === 3) clearInterval(timer);
  }, 20);

  localStorage.setItem('opened', 'yes');
})();
