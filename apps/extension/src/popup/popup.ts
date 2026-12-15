// The popup: pair, pause OpenSecond (it comes back by itself), share a tab, hand back, and see what OpenSecond did, with
// the settings as a sheet. Everything goes through the service worker.

import { SHORT } from "../disclosure";
import { inBackground, messageOf } from "../log";
import { refusal, type Answer, type PopupAsk, type Status } from "../status";
import { clock } from "../pause";
import { builtIn, count, headline, hero, initial, stepCount, tabCount, who, withSite, withoutSite, type Action } from "./view";

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => {
  const element = document.getElementById(id);
  if (!element) throw new Error(`the popup has no #${id}`);
  return element as T;
};
const show = (id: string, on: boolean): void => void $(id).classList.toggle("hide", !on);
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text = ""): HTMLElementTagNameMap[K] =>
  Object.assign(document.createElement(tag), { className, textContent: text });

/** The settings sheet is open. */
let sheet = false;
/** The last status shown: the blocked sites the sheet adds to and removes from. */
let last: Status | null = null;
/** What the primary button and the link under it do now. */
let primaryAction: Action = "share";
let secondaryAction: Action | null = null;

/** The worker's answer, or why none came: Chrome can lose an extension's worker. Pairing waits up to 15 s. */
function ask(message: PopupAsk): Promise<Answer> {
  const wait = message.kind === "accept" ? 15_000 : 5_000;
  return Promise.race([
    chrome.runtime.sendMessage<PopupAsk, Answer>(message),
    new Promise<never>((_, no) => setTimeout(() => no(new Error("no answer")), wait)),
  ]);
}

/** The worker isn't answering: say so, and reload the extension once a minute at most (its pairing stays). */
function dead(cause: unknown): void {
  for (const id of ["offer", "pair", "main", "settings", "gear"]) show(id, false);
  show("boot", true);
  $("status").textContent = `OpenSecond isn't running in this Chrome (${messageOf(cause)})`;
  const reloaded = Number(localStorage.getItem("reloaded") || 0);
  if (Date.now() - reloaded < 60_000) {
    $("err").textContent = "Reload OpenSecond at chrome://extensions in this profile.";
    return;
  }
  localStorage.setItem("reloaded", String(Date.now()));
  $("status").textContent = "OpenSecond isn't running in this Chrome: starting it again…";
  setTimeout(() => chrome.runtime.reload(), 300);
}

async function send(message: PopupAsk): Promise<void> {
  $("err").textContent = "";
  try {
    const answer = await ask(message);
    const refused = refusal(answer);
    if (refused !== null) {
      $("err").textContent = refused;
      if (message.kind !== "status") await send({ kind: "status" });
      return;
    }
    render(answer as Status);
  } catch (cause) {
    dead(cause);
  }
}

/** One of the page's icons (its sprite's `id`). */
function icon(id: string): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "i");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#${id}`);
  svg.append(use);
  return svg;
}

/** Saves the owner's blocked sites. */
const settings = (blocked: string[]): void => void send({ kind: "settings", blocked }).catch(dead);

function render(s: Status): void {
  last = s;
  show("boot", false);
  if (!s.paired) sheet = false;
  show("offer", s.offer !== null);
  $("offerServer").textContent = s.offer?.server ?? "";
  $("offerWhat").textContent = SHORT;
  $("pairWhat").textContent = SHORT;
  show("pair", !s.paired && s.offer === null);
  // A paired profile shown a pairing link keeps its own controls (Pause above all) under the offer.
  show("main", s.paired && !sheet);
  show("settings", s.paired && sheet);
  show("gear", s.paired);
  show("foot", !(s.paired && sheet)); // the sheet is the details: its footer would push it past Chrome's 600 px
  $("gear").classList.toggle("on", sheet);
  $("gear").setAttribute("aria-expanded", String(sheet));
  $("who").textContent = who(s);
  if (s.error && !s.paired) $("err").textContent = s.error; // paired, the hero says why it is offline
  if (!s.paired) {
    $("dot").className = "dot";
    return;
  }
  const h = hero(s);
  $("dot").className = `dot ${h.mode === "handoff" ? "focal" : s.connected ? "ok" : ""}`;
  $("halo").className = `halo ${h.halo}`;
  $("miniHalo").className = `halo ${h.halo}`;
  $("title").textContent = h.title;
  $("sub").textContent = h.sub;
  $("miniTitle").textContent = h.mini[0];
  $("miniSub").textContent = h.mini[1];
  primaryAction = h.primary.action;
  $("primary").className = `btn ${h.primary.tone}`;
  $("primaryIcon").setAttribute("href", `#${h.primary.icon}`);
  $("primaryText").textContent = h.primary.text;
  $("primary").title = h.primary.action === "pause" ? "OpenSecond lets go of its tabs now and comes back by itself in 10 minutes" : "";
  secondaryAction = h.secondary?.action ?? null;
  show("secondary", h.secondary !== null);
  $("secondary").textContent = h.secondary?.text ?? "";
  show("notice", s.notice !== null && s.handoff === null);
  $("notice").textContent = s.notice ?? "";

  $("tabCount").textContent = tabCount(s);
  $("tabs").replaceChildren(
    ...(s.tabs.length
      ? s.tabs.map((t) => {
          const li = el("li", "tab");
          li.append(el("span", "fav", initial(t.title, t.url)), el("span", "ell", t.title || t.url));
          li.title = t.url;
          return li;
        })
      : [el("li", "none", "No tabs in its group right now.")]),
  );
  $("stepCount").textContent = stepCount(s);
  $("steps").replaceChildren(
    ...(s.steps.length
      ? s.steps.map((x) => {
          const li = el("li", "");
          li.append(el("time", "", clock(x.at)), el("span", "", x.text));
          return li;
        })
      : [el("li", "none", "Nothing yet.")]),
  );

  $("blockedCount").textContent = s.blocked.length ? `${count(s.blocked.length, "site")} of yours` : "";
  $("blockedRows").replaceChildren(
    ...(s.blocked.length
      ? s.blocked.map((site) => {
          const li = el("li", "row");
          const remove = el("button", "x");
          remove.title = `Unblock ${site}`;
          remove.setAttribute("aria-label", `Unblock ${site}`);
          remove.append(icon("i-x"));
          remove.addEventListener("click", () => settings(withoutSite(s.blocked, site)));
          li.append(el("span", "ell", site), remove);
          return li;
        })
      : [el("li", "row none", "None of your own yet.")]),
  );
  $("builtin").textContent = builtIn(s);
  $<HTMLInputElement>("notify").checked = s.notifications;
  $("serverAddr").textContent = s.server ?? "";
  $("serverAddr").title = s.server ?? "";
  $("headline").textContent = headline(s);
}

const on = (id: string, message: () => PopupAsk | null): void => {
  $(id).addEventListener("click", () => {
    const m = message();
    if (m) send(m).catch(dead);
  });
};

on("doPair", () => ({ kind: "pair", code: $<HTMLInputElement>("code").value, server: $<HTMLInputElement>("server").value }));
on("review", () => ({ kind: "review" }));
on("dismiss", () => ({ kind: "dismiss" }));
on("primary", () => ({ kind: primaryAction }));
on("secondary", () => (secondaryAction ? { kind: secondaryAction } : null));
on("unpair", () => (confirm("Unpair this Chrome profile from OpenSecond?") ? { kind: "unpair" } : null));

const openSheet = (open: boolean): void => {
  sheet = open;
  if (last) render(last);
};
$("gear").addEventListener("click", () => openSheet(!sheet));
$("done").addEventListener("click", () => openSheet(false));

$("addForm").addEventListener("submit", (event) => {
  event.preventDefault();
  const box = $<HTMLInputElement>("addSite");
  if (!last || !box.value.trim()) return;
  settings(withSite(last.blocked, box.value));
  box.value = "";
});

// Notifications are optional: Chrome asks for them here, on the owner's click, and they can be turned off again.
$<HTMLInputElement>("notify").addEventListener("change", (event) => {
  const box = event.target as HTMLInputElement;
  const wanted: chrome.permissions.Permissions = { permissions: ["notifications"] };
  const change = box.checked ? chrome.permissions.request(wanted) : chrome.permissions.remove(wanted).then((gone) => !gone);
  inBackground(
    change.then((on) => void (box.checked = on)),
    "notifications",
  );
});

send({ kind: "status" }).catch(dead);
setInterval(() => {
  ask({ kind: "status" }).then((answer) => (refusal(answer) === null ? render(answer as Status) : undefined), dead);
}, 2_000);
