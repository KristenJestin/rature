// Put first in every HTML page gpui-servo serves (sandbox.rs), before the page's own scripts.
//
// Servo 0.8 draws an inline <svg> as an image of its own markup: the page's CSS never reaches
// that image, and an icon whose fill, stroke and colour come from a class (Lucide's `svg.i`) is
// drawn black. So each <svg>'s computed paint is written into its elements, colours resolved to
// sRGB (the image's renderer reads no oklch()): when the DOM gains an <svg>, when an attribute
// the CSS may look at changes, when the pointer enters or leaves (`:hover`), when a transition
// ends, when the theme changes.
//
// It is written in attributes of the XML namespace (`xml:fill`), which Servo's CSS does not look
// at, and which are plain ones (`fill`) in the markup the image is made of: Servo serialises them
// without their prefix. So what is computed stays the page's, and an <svg> whose paint did not
// change is not written, so not drawn again. An attribute of the page's own cannot be there
// twice: it is left as it is when it says what is computed (`currentColor` is resolved by the
// image's renderer, from the `color` written here), else replaced, and put back before the next
// reading.
//
// A mutation observer runs before Servo lays the page out: no icon is drawn unstyled. But Servo
// draws an <svg> that is new or changed a few frames late, and nothing in its place meanwhile,
// were it the same as one just removed. So the icons drawn once are kept, as images Servo holds by
// their address: an <svg> made again wears its own as a background, there in the very first frame,
// and what Servo draws of it later is put out of sight (`dress`, `keep`). For one never drawn, the
// engine is told (CHANGED), and keeps the last frame until the images are there (hold.rs).
(() => {
  "use strict";
  const SVG = "http://www.w3.org/2000/svg";
  const XML = "http://www.w3.org/XML/1998/namespace";
  // Servo serialises an <svg> again only when one of its own attributes changes: this one does.
  const SERIAL = "data-gpui-servo-paint";
  // engine.rs knows it by this very text, and does not show it.
  const CHANGED = "gpui-servo: icons changed";
  // All inherited: a child is written only what it does not inherit from its parent.
  const PAINT = [
    "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit",
    "stroke-dasharray", "stroke-dashoffset", "stroke-opacity", "fill-opacity", "fill-rule", "color",
  ];
  const COLOURS = new Set(["fill", "stroke", "color"]);
  const STYLING = new Set(["class", "style", ...PAINT]);
  // Taken before the page can replace it.
  const tell = console.debug.bind(console, CHANGED);
  // The elements written once already.
  const known = new WeakSet();
  // The page's own attributes replaced, by element: their names and what the page wrote.
  const replaced = new WeakMap();
  let serial = 0;

  // Which kept drawing an <svg> wears.
  const KEPT = "data-gpui-servo-kept";
  // What bounds the drawings kept for as long as the page is open: how many (one per markup and
  // size), the longest side, in CSS pixels, and the length of the markup. An <svg> past them, a
  // chart, is drawn as Servo does.
  const MOST = 512;
  const LARGEST = 64;
  const LONGEST = 8192;
  // By markup: its number, its address, the sizes it was drawn at, whether Servo holds it.
  const drawings = new Map();
  let drawn = 0;
  // The <svg>s drawn by Servo alone, whose drawing is to be kept once the page is at rest.
  const toKeep = new Set();
  let waiting = false;
  let sheet = null;
  // Taken before the page can replace it.
  const later = setTimeout.bind(globalThis);
  const serializer = new XMLSerializer();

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

  // The page's own attributes put back in `svg`; whether there was one.
  function restore(svg) {
    let any = false;
    for (const el of [svg, ...svg.querySelectorAll("*")]) {
      const own = replaced.get(el);
      if (!own) continue;
      for (const [name, value] of own) el.setAttribute(name, value);
      replaced.delete(el);
      any = true;
    }
    return any;
  }

  // The paint of each element of `svg`, and its parent's, which it inherits (null for `svg`):
  // read before anything is written, so that Servo works the page's style out once.
  function read(svg) {
    const painted = new Map([[svg, paintOf(svg)]]);
    const all = [[svg, painted.get(svg), null]];
    for (const el of svg.querySelectorAll("*")) {
      painted.set(el, paintOf(el));
      all.push([el, painted.get(el), painted.get(el.parentElement) || painted.get(svg)]);
    }
    return all;
  }

  // Whether `own`, an attribute as the page wrote it, says the computed `value`. A `false` too
  // many (a colour by its name) only costs a drawing.
  function says(own, value, color) {
    const v = own.trim().toLowerCase();
    if (v === "currentcolor") return value === color;
    if (v.startsWith("url(")) return value.startsWith("url(");
    const hex = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/.exec(v.replace(/^#(.)(.)(.)$/, "#$1$1$2$2$3$3"));
    if (hex) return value === rgb(...hex.slice(1).map((c) => parseInt(c, 16)), 1);
    return v === value || (v !== "" && Number(v) === parseFloat(value));
  }

  function write(el, name, values, parent) {
    const value = values[name];
    const own = el.getAttribute(name);
    const kept = own !== null && (!value || says(own, value, values.color));
    if (own !== null && !kept) {
      if (!replaced.has(el)) replaced.set(el, new Map());
      replaced.get(el).set(name, own);
      el.setAttribute(name, value);
    }
    const wanted = own === null && value && !(parent && value === parent[name]) ? value : null;
    if (wanted === el.getAttributeNS(XML, name)) return own !== null && !kept;
    if (wanted === null) el.removeAttributeNS(XML, name);
    else el.setAttributeNS(XML, "xml:" + name, wanted);
    return true;
  }

  // What Servo draws of `svg`, painted, whatever tells it from another that looks the same; null
  // for one not to be kept.
  function markup(svg) {
    if (!svg.hasAttribute("viewBox") || svg.querySelector("use, image, foreignObject")) return null;
    const copy = svg.cloneNode(true);
    copy.removeAttribute(KEPT);
    copy.removeAttribute(SERIAL);
    // Its own style sheet may look at them.
    if (!copy.querySelector("style")) {
      for (const { name } of Array.from(copy.attributes)) {
        if (name === "class" || name === "id" || /^(data|aria)-/.test(name)) copy.removeAttribute(name);
      }
    }
    const text = serializer.serializeToString(copy);
    return text.length <= LONGEST ? text : null;
  }

  // `svg` given its kept drawing, if there is one; whether there is.
  function dress(svg) {
    const text = markup(svg);
    const drawing = text && drawings.get(text);
    if (drawing && drawing.ready) {
      if (svg.getAttribute(KEPT) !== drawing.id) svg.setAttribute(KEPT, drawing.id);
      return true;
    }
    svg.removeAttribute(KEPT);
    if (text && drawn < MOST) {
      toKeep.add(svg);
      if (!waiting) later(keep, 150);
      waiting = true;
    }
    return false;
  }

  const rule = ({ id, url }) => `svg[${KEPT}="${id}"] { background-image: url("${url}") !important; }`;

  // The kept drawings' style sheet, put in the page, again if the page took it out.
  function hang() {
    if (!sheet) sheet = document.createElement("style");
    const ready = Array.from(drawings.values()).filter((drawing) => drawing.ready);
    sheet.textContent = [
      `svg[${KEPT}] { background-position: 0 0 !important; background-size: 100% 100% !important;
        background-repeat: no-repeat !important; background-origin: content-box !important;
        object-position: -99999px 0 !important; }`,
      ...ready.map(rule),
    ].join("\n");
    (document.head || document.documentElement).append(sheet);
  }

  // The width and height an <svg> is drawn at, in CSS pixels; null for one not to be kept: not
  // displayed, too large, or whose background or place in its box is the page's own.
  function drawnAt(svg) {
    const style = getComputedStyle(svg);
    if (style.backgroundImage !== "none" || (style.objectFit || "fill") !== "fill") return null;
    const side = (size, ...ends) => {
      let length = parseFloat(style[size]);
      if (style.boxSizing === "border-box") {
        for (const end of ends) length -= parseFloat(style["padding" + end]) + parseFloat(style["border" + end + "Width"]);
      }
      return length > 0 && length <= LARGEST ? length : 0;
    };
    const width = side("width", "Left", "Right");
    const height = side("height", "Top", "Bottom");
    return width && height ? [width, height] : null;
  }

  // The drawings of `toKeep` made by Servo a second time, as backgrounds nobody sees, so that it
  // holds them at these sizes; then ready for the next <svg>s of the same markup. Run by a timer:
  // the page is laid out already, and none of its changes waits for the observer.
  function keep() {
    waiting = false;
    const added = [];
    const boxes = [];
    for (const svg of toKeep) {
      const size = svg.isConnected && drawn < MOST && drawnAt(svg);
      const text = size && markup(svg);
      if (!text) continue;
      let drawing = drawings.get(text);
      if (!drawing) {
        const url = "data:image/svg+xml," + encodeURIComponent(text);
        drawing = { id: String(drawings.size + 1), url, sizes: new Set(), ready: false };
        drawings.set(text, drawing);
        added.push(drawing);
      }
      if (drawing.sizes.has(size.join())) continue;
      drawing.sizes.add(size.join());
      drawn += 1;
      boxes.push([drawing.url, size]);
    }
    toKeep.clear();
    if (!boxes.length) return;
    const room = document.createElement("div");
    room.style.cssText = "all: initial; position: fixed; left: 0; top: 0; width: 0; height: 0; pointer-events: none";
    for (const [url, [width, height]] of boxes) {
      const box = document.createElement("div");
      box.style.cssText = `all: initial; position: absolute; left: 0; top: 0; pointer-events: none;
        width: ${width}px; height: ${height}px; background: url("${url}") 99999px 0 / 100% 100% no-repeat`;
      room.append(box);
    }
    document.documentElement.append(room);
    observer.takeRecords();
    const loaded = added.map((drawing) => new Promise((resolve) => {
      const image = document.createElement("img");
      image.onload = () => resolve(drawing);
      image.onerror = () => resolve(null);
      image.src = drawing.url;
    }));
    // Loaded, they are still to be drawn at their size: a few frames.
    Promise.all(loaded).then((all) => later(() => {
      room.remove();
      for (const drawing of all) if (drawing) drawing.ready = true;
      hang();
      observer.takeRecords();
    }, 100));
  }

  // The <svg>s of `svgs` given their paint, and, when Servo is to draw them again, their drawing
  // if it is kept; the engine told when one is not. Changed here or, those of `moved`, by the
  // page; the others are left as they are.
  function paint(svgs, moved = new Set()) {
    let told = false;
    const back = Array.from(svgs, (svg) => [svg, restore(svg)]);
    for (const [svg, restored, elements] of back.map(([svg, any]) => [svg, any, read(svg)])) {
      let changed = restored || !known.has(svg);
      for (const [el, values, parent] of elements) {
        if (!known.has(el)) {
          known.add(el);
          // Markup of a painted <svg> put back through innerHTML: plain attributes by now, which
          // the ones written here would double.
          for (const name of PAINT) {
            if (el.getAttributeNS(XML, name) === null) el.removeAttribute("xml:" + name);
          }
        }
        for (const name of PAINT) changed = write(el, name, values, parent) || changed;
      }
      if (changed) svg.setAttribute(SERIAL, String(++serial));
      if ((changed || moved.has(svg)) && !dress(svg)) told = true;
    }
    // These writes are not the page's.
    observer.takeRecords();
    if (told) tell();
  }

  // The outermost <svg> holding `node`, which Servo draws as one image.
  function outermost(node) {
    let svg = node.closest("svg");
    while (svg && svg.parentElement) {
      const up = svg.parentElement.closest("svg");
      if (!up) break;
      svg = up;
    }
    return svg;
  }

  // The outermost <svg>s in `node`, or the one holding it.
  function within(node) {
    const holder = outermost(node);
    if (holder) return [holder];
    return Array.from(node.querySelectorAll("svg")).filter((svg) => outermost(svg) === svg);
  }

  const paintAll = () => paint(document.documentElement ? within(document.documentElement) : []);

  function mutated(records) {
    if (sheet && !sheet.isConnected) hang();
    let all = false;
    const some = new Set();
    // Those the page did to what makes Servo draw one again.
    const moved = new Set();
    const add = (node) => within(node).forEach((svg) => some.add(svg));
    const move = (node) => within(node).forEach((svg) => some.add(svg) && moved.add(svg));
    for (const { type, target, attributeName, addedNodes } of records) {
      if (type === "attributes") {
        if (target.namespaceURI !== SVG) {
          // A class may style what is beside its element too (`.open ~ svg`).
          if (attributeName === "class") all = true;
          else add(target);
        } else if (STYLING.has(attributeName) || target.localName === "svg") {
          // The page wrote it again: what it was before is no longer its own.
          replaced.get(target)?.delete(attributeName);
          // Any attribute of an <svg> makes Servo draw it again.
          (target.localName === "svg" ? move : add)(target);
        }
        continue;
      }
      if (target.nodeType === 1 && target.namespaceURI === SVG) move(target);
      for (const node of addedNodes) {
        if (node.nodeType !== 1 || !node.isConnected) continue;
        if (node.localName === "style" || node.localName === "link") all = true;
        move(node);
      }
    }
    if (all) add(document.documentElement);
    if (some.size) paint(some, moved);
  }

  const observer = new MutationObserver(mutated);
  observer.observe(document, { childList: true, subtree: true, attributes: true });

  // What the page changed and the observer was not called for yet, then `node`'s icons.
  function follow(node) {
    mutated(observer.takeRecords());
    const svgs = within(node);
    if (svgs.length) paint(svgs);
  }

  // The pointer went from an element to another: `:hover` changed on the ones that hold only one
  // of the two, and the icons they hold may be styled by it.
  function hovered({ target, relatedTarget: other }) {
    if (!(target instanceof Element) || (other && target.contains(other))) return;
    let top = target;
    while (top.parentElement && !(other && top.parentElement.contains(other))) top = top.parentElement;
    follow(top);
  }
  addEventListener("mouseover", hovered, true);
  addEventListener("mouseout", hovered, true);
  // A colour that changes little by little is followed once it has: an image is drawn too late
  // for each step.
  for (const type of ["transitionend", "transitioncancel"]) {
    addEventListener(type, ({ target }) => target instanceof Element && follow(target), true);
  }

  document.addEventListener("DOMContentLoaded", paintAll);
  addEventListener("load", paintAll);
  try {
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", paintAll);
  } catch (e) {}
  // The engine calls it when the theme changes, should the media query's event not come.
  globalThis[Symbol.for("gpui-servo.paint")] = paintAll;
})();
