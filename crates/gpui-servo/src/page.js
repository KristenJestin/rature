// Put first in every HTML page gpui-servo serves (sandbox.rs), before the page's own scripts.
//
// Servo 0.8 draws an inline <svg> as an image of its own markup: the page's CSS never reaches
// that image, and an icon whose fill, stroke and colour come from a class (Lucide's `svg.i`) is
// drawn black. Each <svg>'s computed paint is written into its elements' attributes, colours
// resolved to sRGB (the image's renderer reads no oklch()), and written again whenever the DOM
// gains an <svg>, a class or a style changes, or the theme does.
(() => {
  "use strict";
  const SVG = "http://www.w3.org/2000/svg";
  // All inherited: a child is written only what it does not inherit from its parent.
  const PAINT = [
    "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit",
    "stroke-dasharray", "stroke-dashoffset", "stroke-opacity", "fill-opacity", "fill-rule",
  ];
  const COLOURS = new Set(["fill", "stroke"]);
  // The <svg>'s own attributes as the page wrote them: put back before each reading, so that
  // a colour the page changes since is read again rather than the one written last time.
  const originals = new WeakMap();
  let serial = 0;

  const channel = (c) => {
    const v = c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055;
    return Math.round(Math.min(1, Math.max(0, v)) * 255);
  };
  const number = (text, whole) => {
    const t = (text || "0").trim();
    if (t === "none") return 0;
    return t.endsWith("%") ? (parseFloat(t) / 100) * whole : parseFloat(t);
  };
  const rgb = (r, g, b, alpha) =>
    alpha < 1 ? `rgba(${r}, ${g}, ${b}, ${alpha})` : `rgb(${r}, ${g}, ${b})`;

  // A computed colour as sRGB: currentcolor resolved, oklch(), oklab() and color(srgb …) turned
  // into rgb(); anything else left as it is.
  function colour(value, style) {
    let v = value.trim();
    if (/^currentcolor$/i.test(v)) v = style.color.trim();
    const m = /^(oklch|oklab|color)\(\s*([^)]*)\)$/i.exec(v);
    if (!m) return v;
    const [main, alphaText] = m[2].split("/");
    const parts = main.trim().split(/[\s,]+/);
    const alpha = alphaText === undefined ? 1 : number(alphaText, 1);
    const kind = m[1].toLowerCase();
    if (kind === "color") {
      if (parts[0].toLowerCase() !== "srgb") return v;
      const [r, g, b] = parts.slice(1, 4).map((p) => Math.round(Math.min(1, Math.max(0, number(p, 1))) * 255));
      return rgb(r, g, b, alpha);
    }
    const L = number(parts[0], 1);
    let a, b;
    if (kind === "oklch") {
      const C = number(parts[1], 0.4);
      const h = (parseFloat(parts[2]) || 0) * (Math.PI / 180);
      a = C * Math.cos(h);
      b = C * Math.sin(h);
    } else {
      a = number(parts[1], 0.4);
      b = number(parts[2], 0.4);
    }
    const l = Math.pow(L + 0.3963377774 * a + 0.2158037573 * b, 3);
    const mm = Math.pow(L - 0.1055613458 * a - 0.0638541728 * b, 3);
    const s = Math.pow(L - 0.0894841775 * a - 1.291485548 * b, 3);
    return rgb(
      channel(4.0767416621 * l - 3.3077115913 * mm + 0.2309699292 * s),
      channel(-1.2684380046 * l + 2.6097574011 * mm - 0.3413193965 * s),
      channel(-0.0041960863 * l - 0.7034186147 * mm + 1.707614701 * s),
      alpha,
    );
  }

  function paintOf(el) {
    const style = getComputedStyle(el);
    const values = {};
    for (const name of PAINT) {
      let value = style.getPropertyValue(name).trim();
      if (value && COLOURS.has(name) && !value.startsWith("url(")) value = colour(value, style);
      values[name] = value;
    }
    return values;
  }

  function set(el, name, value) {
    if (value === null) {
      if (!el.hasAttribute(name)) return false;
      el.removeAttribute(name);
      return true;
    }
    if (el.getAttribute(name) === value) return false;
    el.setAttribute(name, value);
    return true;
  }

  function paint(svg) {
    let changed = false;
    let saved = originals.get(svg);
    if (!saved) {
      saved = {};
      for (const name of PAINT) saved[name] = svg.getAttribute(name);
      originals.set(svg, saved);
    } else {
      for (const name of PAINT) changed = set(svg, name, saved[name]) || changed;
    }
    const painted = new Map();
    const own = paintOf(svg);
    painted.set(svg, own);
    for (const name of PAINT) if (own[name]) changed = set(svg, name, own[name]) || changed;
    for (const el of svg.querySelectorAll("*")) {
      const values = paintOf(el);
      painted.set(el, values);
      const parent = painted.get(el.parentElement) || own;
      for (const name of PAINT) {
        if (values[name] && values[name] !== parent[name]) {
          changed = set(el, name, values[name]) || changed;
        }
      }
    }
    // Servo serialises an <svg> again only when one of its own attributes changes.
    if (changed) svg.setAttribute("data-gpui-servo-paint", String(++serial));
  }

  // The outermost <svg> holding `node`, which Servo draws as one image.
  function outermost(node) {
    let svg = node.closest ? node.closest("svg") : null;
    while (svg && svg.parentElement) {
      const up = svg.parentElement.closest("svg");
      if (!up) break;
      svg = up;
    }
    return svg;
  }

  function paintAll() {
    for (const svg of document.querySelectorAll("svg")) {
      if (outermost(svg) === svg) paint(svg);
    }
  }

  function mutated(records) {
    let all = false;
    const some = new Set();
    for (const record of records) {
      const target = record.target;
      if (record.type === "attributes") {
        // A class or a style changed outside an SVG: what it inherits may have.
        if (target.namespaceURI !== SVG) {
          all = true;
          break;
        }
        const svg = outermost(target);
        if (svg) some.add(svg);
        continue;
      }
      if (target.nodeType === 1 && target.namespaceURI === SVG) {
        const svg = outermost(target);
        if (svg) some.add(svg);
      }
      for (const node of record.addedNodes) {
        if (node.nodeType !== 1) continue;
        if (node.namespaceURI === SVG && node.localName === "svg") some.add(outermost(node) || node);
        for (const svg of node.querySelectorAll("svg")) {
          if (outermost(svg) === svg) some.add(svg);
        }
      }
    }
    if (all) paintAll();
    else for (const svg of some) paint(svg);
  }

  new MutationObserver(mutated).observe(document, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["class", "style"],
  });
  document.addEventListener("DOMContentLoaded", paintAll);
  addEventListener("load", paintAll);
  try {
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", paintAll);
  } catch (e) {}
  // The engine calls it when the theme changes, should the media query's event not come.
  globalThis[Symbol.for("gpui-servo.paint")] = paintAll;
})();
