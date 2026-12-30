"use strict";
// Loaded before the page is drawn, so a light theme never starts with a dark flash.
const THEMES = ["geeknet", "calltech", "clean", "dark", "light"];
const SIZES = ["1", "1.15", "1.3"];
function setLook(theme, size) {
  document.documentElement.dataset.theme = THEMES.includes(theme) ? theme : THEMES[0];
  document.documentElement.style.setProperty("--size", SIZES.includes(size) ? size : SIZES[0]);
}
setLook(localStorage.getItem("theme"), localStorage.getItem("size"));
