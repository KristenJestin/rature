// Says in the console, each line starting with "T", what the page sees of what is done to it.
(function () {
  "use strict";
  const say = (...words) => console.log(["T", ...words].join(" "));
  const field = document.getElementById("field");
  const dark = () => matchMedia("(prefers-color-scheme: dark)").matches;

  document.getElementById("button").addEventListener("click", function () {
    localStorage.setItem("tide", "high");
    sessionStorage.setItem("moon", "full");
    say("clicked");
  });
  field.addEventListener("input", () => say("typed", field.value));
  addEventListener("scroll", () => say("scrolled", Math.round(scrollY)));

  let was = dark();
  setInterval(function () {
    if (dark() !== was) {
      was = !was;
      say("theme", was ? "dark" : "light");
    }
  }, 200);

  function ready() {
    const icon = document.getElementById("icon");
    // Where gpui-servo writes an icon's paint (page.js).
    const paint = (name) => icon.getAttributeNS("http://www.w3.org/XML/1998/namespace", name);
    say(
      "ready",
      "origin=" + location.origin,
      "secure=" + isSecureContext,
      "dark=" + dark(),
      "field=" + field.value,
      "local=" + localStorage.getItem("tide"),
      "session=" + sessionStorage.getItem("moon"),
      "scroll=" + Math.round(scrollY),
      "icon=" + [paint("fill"), paint("stroke")].join("|").replace(/ /g, ""),
    );
  }

  addEventListener("load", function () {
    Promise.allSettled([
      fetch("notes.md"),
      fetch("../secret.txt"),
      fetch("file:///etc/hostname"),
      fetch("https://example.com/"),
      fetch("http://127.0.0.1:9/"),
    ]).then(function (all) {
      say("fetched", all.map((one) => one.status).join(","));
      setTimeout(ready, 500);
    });
  });
})();
