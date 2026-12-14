// The scripts the extension runs in the pages of OpenSecond's tabs, as text for DevTools' Runtime.evaluate and
// Page.addScriptToEvaluateOnNewDocument.

/** The isolated world the pill, the cursor and the password check live in: the page's own scripts can't reach it. */
export const PILL_WORLD = "opensecond-pill";
/** The binding the pill's Pause calls (in its isolated world only). */
export const PILL_BINDING = "__opensecondPause";
/** The binding a page calls just before it closes itself (in the page's own world), so the server hears who closed it. */
export const CLOSING_BINDING = "__opensecondClosing";

const PILL_HOST = "opensecond-pill-host";
const CURSOR_HOST = "opensecond-cursor-host";
const POINT = "__opensecondPoint";
/** The island's state in the isolated world, `[mode, line]`: kept apart from its drawing, so it can come first. */
const ISLAND_STATE = "__opensecondIslandState";
/** Redraws the island from its state (in the isolated world). */
const ISLAND_PAINT = "__opensecondIsland";

/** The official 5:3:7 eclipse mark, one flat colour. */
const MARK =
  '<svg width="18" height="18" viewBox="-54 -54 108 108" aria-hidden="true"><circle cx="-14" r="35"/><path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z"/></svg>';

/** The island's own style, inside its closed shadow root: the host's `all: initial` leaves nothing of the page's to inherit. */
const ISLAND_CSS = [
  ":host{all:initial}",
  '.isl{box-sizing:border-box;display:flex;align-items:center;gap:12px;max-width:min(560px,calc(100vw - 24px));padding:8px 8px 8px 12px;border-radius:22px;background:#0b0c0f;color:#f2f3f5;box-shadow:0 10px 32px rgba(0,0,0,.3),0 0 0 1px rgba(255,255,255,.09);font:13px/1.25 -apple-system,BlinkMacSystemFont,"Segoe UI",system-ui,sans-serif;-webkit-font-smoothing:antialiased;white-space:nowrap;cursor:pointer;user-select:none;transition:padding .3s cubic-bezier(.22,1,.36,1),gap .3s cubic-bezier(.22,1,.36,1)}',
  "svg{flex:none;display:block;fill:currentColor}",
  ".tx{display:flex;flex-direction:column;gap:1px;min-width:0}",
  "b{font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis}",
  ".l{color:#a3a9b6;font-size:12px;overflow:hidden;text-overflow:ellipsis}",
  ".wave{display:flex;gap:2px;align-items:center;height:14px;flex:none}",
  ".wave i{width:2.5px;height:4px;border-radius:2px;background:#f2f3f5;animation:w 1s ease-in-out infinite}",
  ".wave i:nth-child(2){animation-delay:.15s}.wave i:nth-child(3){animation-delay:.3s}.wave i:nth-child(4){animation-delay:.45s}",
  "@keyframes w{0%,100%{height:4px}50%{height:13px}}",
  'button{all:unset;box-sizing:border-box;flex:none;height:30px;padding:0 14px;border-radius:999px;background:rgba(255,255,255,.14);color:#fff;font:600 12.5px/30px -apple-system,BlinkMacSystemFont,"Segoe UI",system-ui,sans-serif;cursor:pointer}',
  "button:hover{background:rgba(255,255,255,.22)}button.cta{background:#5b5ce6}button.cta:hover{background:#6b6cf0}",
  ".turn .wave{display:none}",
  ".mini{gap:10px;padding:7px 12px}.mini .l,.mini button{display:none}",
  "@media (prefers-reduced-motion:reduce){.wave i{animation:none;height:8px}.isl{transition:none}}",
].join("");

const SECRET_AUTOCOMPLETE = "/current-password|new-password|one-time-code/i";
const SECRET_FIELD = `(e) => !!e && e.tagName === "INPUT" && (String(e.type).toLowerCase() === "password" || ${SECRET_AUTOCOMPLETE}.test(e.getAttribute("autocomplete") || ""))`;
/** The isolated world's memory of the fields that were password or code fields in this document. */
const WAS_SECRET = "__opensecondWasSecret";

/**
 * Remembers, in the isolated world, every field that is or was a password or code field in this document: one whose
 * type is changed from password to text (or whose autocomplete loses its secret word) stays one for the password
 * guard. Every field there when OpenSecond comes, and every one added or changed after.
 */
export const SECRET_MEMORY = `(() => {
  if (globalThis.${WAS_SECRET}) return;
  const was = (globalThis.${WAS_SECRET} = new WeakSet());
  const secret = ${SECRET_FIELD};
  const mark = (e) => { if (secret(e)) was.add(e); };
  const scan = (root) => { mark(root); for (const e of root.querySelectorAll ? root.querySelectorAll("input") : []) mark(e); };
  new MutationObserver((records) => {
      for (const r of records) {
        if (r.type === "attributes") {
          const old = r.oldValue || "";
          if ((r.attributeName === "type" && old.toLowerCase() === "password") || (r.attributeName === "autocomplete" && ${SECRET_AUTOCOMPLETE}.test(old))) was.add(r.target);
          mark(r.target);
        } else for (const n of r.addedNodes) if (n.nodeType === 1) scan(n);
      }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["type", "autocomplete"], attributeOldValue: true });
  if (document.documentElement) scan(document.documentElement);
})();`;

/** The island's host's style: every property important, so the page's own CSS can't hide or move it. */
const HOST_STYLE = [
  ["all", "initial"],
  ["position", "fixed"],
  ["z-index", "2147483647"],
  ["left", "50%"],
  ["top", "10px"],
  ["transform", "translateX(-50%)"],
  ["display", "block"],
  ["visibility", "visible"],
  ["opacity", "1"],
  ["pointer-events", "auto"],
  ["clip-path", "none"],
  ["filter", "none"],
]
  .map(([name, value]) => `${name}:${value} !important`)
  .join(";");

/**
 * The island at the top centre of every page OpenSecond drives, "OpenSecond is driving" with what it does now and a
 * Pause, and OpenSecond's own cursor. A click on the island folds it into a small eclipse pill, and opens it again. In
 * the owner's turn (a hand-off) it says so, with Hand back instead of Pause: only the owner can press it then, since the
 * server lets the assistant do nothing in the browser until the turn is over (the worker checks the turn too). Drawn
 * from the isolated world in a closed shadow root that is aria-hidden, so the assistant's snapshots never see it, and
 * the page's scripts can't press it either. The page can't take it away: removed, it comes back; its style is all
 * important and put back when changed; and it is kept the page's last element, above what the page adds. OpenSecond
 * never takes the owner's focus: its tabs open behind theirs and its clicks and keys go to its tab alone through
 * chrome.debugger; the cursor shows where its mouse events went, for when the owner looks. The same script keeps the
 * password guard's memory (SECRET_MEMORY), in every frame.
 */
export const PILL = `(() => {
  ${SECRET_MEMORY}
  if (self !== top) return; // Chrome runs it in every frame too: one island per page, the top frame's
  if (globalThis.__opensecondPill) return globalThis.__opensecondPill();
  let host = null, cursor = null, at = null, timer = 0, ui = null, mini = false;
  const watchers = [];
  const style = "${HOST_STYLE}";
  const stop = () => {
    clearInterval(timer);
    for (const w of watchers) w.disconnect();
    host?.remove(); cursor?.remove();
    delete globalThis.__opensecondPill; delete globalThis.__opensecondStop; delete globalThis.${POINT}; delete globalThis.${ISLAND_PAINT};
  };
  const paint = () => {
    if (!ui) return;
    const [mode, line] = Array.isArray(globalThis.${ISLAND_STATE}) ? globalThis.${ISLAND_STATE} : ["drive", ""];
    const turn = mode === "turn";
    ui.box.className = "isl" + (turn ? " turn" : "") + (mini ? " mini" : "");
    ui.title.textContent = turn ? "Your turn" : "OpenSecond is driving";
    ui.line.textContent = String(line || (turn ? "Hand back when you're done" : "Only in its own tab group"));
    ui.button.textContent = turn ? "Hand back" : "Pause";
    ui.button.className = turn ? "cta" : "";
    ui.button.title = turn ? "Hand the browser back to OpenSecond" : "OpenSecond lets go now and comes back by itself in 10 minutes";
  };
  const draw = () => {
    if (typeof ${PILL_BINDING} !== "function") return stop(); // OpenSecond's link to the tab is gone
    const root = document.documentElement;
    if (!root) return;
    for (const old of document.querySelectorAll("#${PILL_HOST}")) if (old !== host) old.remove();
    if (!host) {
      host = document.createElement("div"); host.id = "${PILL_HOST}"; host.setAttribute("aria-hidden", "true");
      const shadow = host.attachShadow({ mode: "closed" });
      shadow.innerHTML = '<style>${ISLAND_CSS}</style><div class="isl">${MARK}<div class="tx"><b></b><span class="l"></span></div><span class="wave"><i></i><i></i><i></i><i></i></span><button></button></div>';
      ui = { box: shadow.querySelector(".isl"), title: shadow.querySelector("b"), line: shadow.querySelector(".l"), button: shadow.querySelector("button") };
      ui.button.addEventListener("click", (e) => { e.stopPropagation(); ${PILL_BINDING}(ui.box.classList.contains("turn") ? "handback" : "pause"); });
      ui.box.addEventListener("click", () => { mini = !mini; paint(); });
      paint();
      const kept = new MutationObserver(() => { if (host.getAttribute("style") !== style) host.setAttribute("style", style); });
      kept.observe(host, { attributes: true });
      watchers.push(kept);
    }
    if (host.getAttribute("style") !== style) host.setAttribute("style", style);
    if (host.getAttribute("aria-hidden") !== "true") host.setAttribute("aria-hidden", "true");
    if (host.parentNode !== root || root.lastElementChild !== host) root.appendChild(host);
  };
  const point = () => {
    if (!document.documentElement) return;
    if (!cursor || !cursor.isConnected) {
      document.getElementById("${CURSOR_HOST}")?.remove();
      cursor = document.createElement("div"); cursor.id = "${CURSOR_HOST}"; cursor.setAttribute("aria-hidden", "true");
      cursor.style.cssText = "all:initial;position:fixed;z-index:2147483647;left:0;top:0;pointer-events:none;transition:transform .12s ease-out;display:none";
      const root = cursor.attachShadow({ mode: "closed" });
      root.innerHTML = '<style>svg{display:block;filter:drop-shadow(0 1px 2px rgba(0,0,0,.35))}b{position:absolute;left:-9px;top:-9px;width:18px;height:18px;border-radius:50%;background:rgba(11,12,15,.28);box-shadow:0 0 0 1px rgba(255,255,255,.6);transform:scale(0);opacity:0}b.on{animation:c .45s ease-out}@keyframes c{0%{transform:scale(.4);opacity:1}100%{transform:scale(1.8);opacity:0}}</style><b></b><svg width="22" height="22" viewBox="0 0 22 22"><path d="M3 2l15 8.2-6.6 1.6L8.6 19z" fill="#0b0c0f" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';
      cursor.ring = root.querySelector("b");
      document.documentElement.appendChild(cursor);
    }
    if (at) { cursor.style.display = "block"; cursor.style.transform = "translate(" + at[0] + "px," + at[1] + "px)"; }
  };
  globalThis.${POINT} = (x, y, type) => { at = [x, y]; point();
    const r = type === "mousePressed" && cursor?.ring; if (r) { r.classList.remove("on"); void r.offsetWidth; r.classList.add("on"); } };
  globalThis.${ISLAND_PAINT} = paint;
  globalThis.__opensecondPill = draw;
  globalThis.__opensecondStop = stop;
  draw(); document.addEventListener("DOMContentLoaded", draw);
  const page = new MutationObserver(() => { if (globalThis.__opensecondPill) { draw(); if (at) point(); } });
  page.observe(document, { childList: true, subtree: true });
  watchers.push(page);
  timer = setInterval(draw, 1000);
})()`;

/** The island and the cursor gone, and their watchers stopped, when OpenSecond lets go of the tab (in the island's world). */
export const UNPILL = `globalThis.__opensecondStop?.(); document.getElementById("${PILL_HOST}")?.remove(); document.getElementById("${CURSOR_HOST}")?.remove()`;

/** What the island says: OpenSecond driving (with what it does now), or the owner's turn (with why). */
export type IslandMode = "drive" | "turn";

/** The island told its state (in the island's world); kept for the island when its script comes after. */
export function island(mode: IslandMode, line: string): string {
  return `(globalThis.${ISLAND_STATE} = [${JSON.stringify(mode)}, ${JSON.stringify(line.slice(0, 120))}], globalThis.${ISLAND_PAINT}?.())`;
}

/** OpenSecond's cursor moved to (x, y), with a ring on a press. */
export function pointAt(x: number, y: number, type: string): string {
  return `globalThis.${POINT}?.(${x}, ${y}, ${JSON.stringify(type)})`;
}

/**
 * Pages can't tell OpenSecond is attached: their console goes nowhere. Under chrome.debugger every page looks like it has
 * DevTools open, and some sites watch for that and close their own tab: their checks log trap objects (a RegExp's, a
 * Date's or a function's toString, read only when a debugger takes the line) and time console.table; with a quiet
 * console nothing is read and nothing is slow. Nobody reads a page's console here. In the page's own world, as its
 * scripts are; and a page that still closes itself says so first (CLOSING_BINDING), so the server hears who closed
 * the tab.
 */
export const GUARD = `(() => {
  const quiet = () => {};
  for (const k of ["log", "info", "warn", "error", "debug", "dir", "dirxml", "table", "trace", "clear", "group", "groupCollapsed",
    "groupEnd", "count", "countReset", "time", "timeLog", "timeEnd", "timeStamp", "assert", "profile", "profileEnd"])
    try { Object.defineProperty(console, k, { value: quiet, writable: true, configurable: true }); } catch {}
  const close = window.close;
  if (typeof close !== "function" || String(close).includes("${CLOSING_BINDING}")) return;
  try { Object.defineProperty(window, "close", { value: function () { try { globalThis.${CLOSING_BINDING}?.(""); } catch {} return Reflect.apply(close, this, arguments); }, writable: true, configurable: true }); } catch {}
})()`;

/**
 * What has the focus, checked from the isolated world: "secret" for a field that is or was a password or one-time-code
 * field in this document (SECRET_MEMORY), "unknown" when
 * a frame from another site has it (its inside can't be read from here), "plain" otherwise. Through open shadow roots
 * and same-site frames.
 */
export const FOCUS_CHECK = `(() => {
  const was = globalThis.${WAS_SECRET};
  const now = ${SECRET_FIELD};
  const secret = (e) => now(e) || !!(was && was.has(e));
  let el = document.activeElement;
  for (let depth = 0; el && depth < 32; depth++) {
    if (secret(el)) return "secret";
    if (el.shadowRoot && el.shadowRoot.activeElement) { el = el.shadowRoot.activeElement; continue; }
    if (el.tagName === "IFRAME" || el.tagName === "FRAME") {
      let inner = null;
      try { inner = el.contentDocument; } catch {}
      if (!inner) return "unknown";
      el = inner.activeElement;
      continue;
    }
    return "plain";
  }
  return "plain";
})()`;

/** Whether the element a function is called on (`this`), in the isolated world, is or was a password or code field. */
export const ELEMENT_CHECK = `function () { const was = globalThis.${WAS_SECRET}; return (${SECRET_FIELD})(this) || !!(was && was.has(this)); }`;
