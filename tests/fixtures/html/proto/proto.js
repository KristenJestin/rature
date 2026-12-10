// The fictional greenhouse's beds: a list built from data, a class toggled, a timer, icons put
// in as inline SVG. The icons are Lucide's as a page uses them: no paint of their own, their
// fill, stroke and colour all from the page's CSS (`svg.i`).
(function () {
  "use strict";

  const icons = {
    leaf: '<svg class="i" viewBox="0 0 24 24"><path d="M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 4.18 2 8 0 5.5-4.78 10-10 10Z"/><path d="M2 21c0-3 1.85-5.36 5.08-6C9.5 14.52 12 13 13 12"/></svg>',
    drop: '<svg class="i" viewBox="0 0 24 24"><path d="M12 22a7 7 0 0 0 7-7c0-2-1-3.9-3-5.5s-3.5-4-4-6.5c-.5 2.5-2 4.9-4 6.5C6 11.1 5 13 5 15a7 7 0 0 0 7 7z"/></svg>',
  };

  const beds = [
    { name: "Tomatoes", water: 72 },
    { name: "Basil", water: 45 },
    { name: "Peppers", water: 60 },
    { name: "Lettuce", water: 88 },
  ];

  function iconify(root) {
    for (const el of root.querySelectorAll("[data-icon]")) {
      el.innerHTML = icons[el.dataset.icon] || "";
    }
  }

  function render() {
    const main = document.getElementById("beds");
    main.innerHTML = "";
    for (const bed of beds) {
      const card = document.createElement("article");
      card.className = "card";
      card.innerHTML =
        '<h2><span data-icon="drop"></span></h2>' +
        '<div class="meter"><span></span></div><small></small>';
      card.querySelector("h2").append(bed.name);
      card.querySelector(".meter > span").style.width = bed.water + "%";
      card.querySelector("small").textContent = "Water " + bed.water + "%";
      main.append(card);
    }
    iconify(main);
    document.getElementById("log").textContent = beds.length + " beds planned.";
  }

  document.getElementById("toggle").addEventListener("click", function () {
    const dark = document.body.classList.toggle("dark");
    this.textContent = dark ? "Day mode" : "Night mode";
  });

  document.getElementById("add").addEventListener("submit", function (event) {
    event.preventDefault();
    const input = document.getElementById("name");
    const name = input.value.trim();
    if (name) {
      beds.push({ name: name, water: 50 });
      input.value = "";
      render();
    }
  });

  const started = performance.now();
  setInterval(function () {
    const tenths = Math.floor((performance.now() - started) / 100);
    const seconds = Math.floor(tenths / 10);
    const minutes = String(Math.floor(seconds / 60)).padStart(2, "0");
    document.getElementById("clock").textContent =
      minutes + ":" + String(seconds % 60).padStart(2, "0") + "." + (tenths % 10);
  }, 100);

  iconify(document);
  render();
})();
