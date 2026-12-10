// Messages between the page and nook's Rust side.
export const NOOK = window.__NOOK || {};

export function send(msg) {
  window.ipc.postMessage(JSON.stringify(msg));
}

const handlers = new Map();

/** Handle Rust → page messages of type `t` (one handler per type). */
export function on(t, fn) {
  handlers.set(t, fn);
}

window.chrome.webview.addEventListener("message", (e) => {
  let m;
  try {
    m = JSON.parse(e.data);
  } catch {
    return;
  }
  const h = handlers.get(m.t);
  if (h) h(m);
});
