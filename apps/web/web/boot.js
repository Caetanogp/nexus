// Loads the app's WebAssembly. GPUI makes its own canvas, fills the page with it and draws there. A script file, not
// an inline script, so nexus.inc's Content-Security-Policy (no inline scripts without its nonce) lets it run.
import init from "./nexus_web.js";

init({ module_or_path: new URL("./nexus_web_bg.wasm", import.meta.url) })
  .then(() => {
    // GPUI reads keys and clicks from its canvas; focus it so the first click and keystroke land.
    const canvas = document.querySelector("canvas");
    if (canvas) {
      canvas.tabIndex = 0;
      canvas.focus();
    }
  })
  .catch((error) => {
  console.error(error);
  document.body.textContent = "Nexus could not start in this browser.";
  document.body.style.cssText = "font: 14px system-ui; color: #a1a1a6; display: grid; place-items: center;";
});
