// Cards in the bottom-right corner of the panes area: short notices, and (later) agent notifications with buttons.

const MAX = 3;

function host() {
  let h = document.getElementById("toasts");
  if (!h) {
    h = document.createElement("div");
    h.id = "toasts";
    document.getElementById("panes").appendChild(h);
  }
  return h;
}

/**
 * opts: { icon?: html, title?, body, kind?: "warn" | "err" | "", actions?: [{ label, primary?, run }], timeout? }
 * Returns a function that removes the card.
 */
export function toast(opts) {
  const h = host();
  while (h.children.length >= MAX) h.firstElementChild.remove();
  const card = document.createElement("div");
  card.className = `toast ${opts.kind || ""}`;
  card.setAttribute("role", "status");
  if (opts.icon) {
    const i = document.createElement("span");
    i.className = "toast-icon";
    i.innerHTML = opts.icon;
    card.appendChild(i);
  }
  const main = document.createElement("div");
  main.className = "toast-main";
  if (opts.title) {
    const t = document.createElement("div");
    t.className = "toast-title";
    t.textContent = opts.title;
    main.appendChild(t);
  }
  const b = document.createElement("div");
  b.className = "toast-body";
  b.textContent = opts.body || "";
  main.appendChild(b);
  const close = () => card.remove();
  if (opts.actions && opts.actions.length) {
    const row = document.createElement("div");
    row.className = "toast-actions";
    for (const a of opts.actions) {
      const btn = document.createElement("button");
      btn.className = a.primary ? "primary" : "";
      btn.textContent = a.label;
      btn.addEventListener("click", () => {
        close();
        a.run && a.run();
      });
      row.appendChild(btn);
    }
    main.appendChild(row);
  }
  card.appendChild(main);
  h.appendChild(card);
  setTimeout(close, opts.timeout ?? 7000);
  return close;
}

/** A plain notice (settings warnings, errors): same card, no buttons. */
export function notice(_host, text, kind = "err") {
  return toast({ body: text, kind });
}
