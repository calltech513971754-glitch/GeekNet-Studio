"use strict";
// Loaded before the page is drawn, so a light theme never starts with a dark flash.
const THEMES = ["geeknet", "calltech", "clean", "dark", "light"];
function setTheme(name) {
  document.documentElement.dataset.theme = THEMES.includes(name) ? name : THEMES[0];
}
setTheme(localStorage.getItem("theme"));
