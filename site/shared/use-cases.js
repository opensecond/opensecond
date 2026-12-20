// The teammates directory on /use-cases/: category filter, search, the "See how it works" drawer and the import window.
// Every card is in the page already; this only shows, hides and opens things. A teammate's recipe never reaches the
// website: an import hands OpenSecond a name, and the app looks the rest up.

const slugOk = (slug) => /^[a-z0-9]+(-[a-z0-9]+)*$/.test(slug);

/** The link that opens a teammate in the app. It carries the teammate's name and nothing else. */
export function importLink(slug) {
  if (!slugOk(slug)) throw new TypeError(`not a teammate: ${slug}`);
  return `opensecond://import/teammate/${slug}`;
}

/** The same thing as text, to paste into the app. */
export function importCode(slug) {
  if (!slugOk(slug)) throw new TypeError(`not a teammate: ${slug}`);
  return `opensecond:teammate/${slug}`;
}

const fold = (s) => s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();

/** Teammates in a category ("all" for every one) whose text has every word of the query. */
export function filterTeammates(items, { category = "all", query = "" } = {}) {
  const words = fold(query).split(/\s+/).filter(Boolean);
  return items.filter((it) => {
    if (category !== "all" && it.category !== category) return false;
    const text = fold(it.text);
    return words.every((w) => text.includes(w));
  });
}

async function mount(root) {
  const { mountAll, hop } = await import("./cast.js?v=a831870806");
  const $ = (sel, from = root) => from.querySelector(sel);
  const cards = [...root.querySelectorAll("[data-teammate]")];
  const items = cards.map((el) => ({
    el,
    slug: el.dataset.teammate,
    category: el.dataset.category,
    text: `${el.textContent} ${el.querySelector("template").content.textContent} ${el.dataset.keywords}`,
  }));
  const pills = [...root.querySelectorAll("[data-filter]")];
  const search = $("[data-search]");
  const status = $("[data-status]");
  let category = "all";

  function apply() {
    const query = search.value;
    const shown = new Set(filterTeammates(items, { category, query }));
    for (const it of items) it.el.hidden = !shown.has(it);
    for (const group of root.querySelectorAll("[data-group]")) {
      group.hidden = !group.querySelector("[data-teammate]:not([hidden])");
    }
    for (const pill of pills) {
      pill.setAttribute("aria-pressed", String(pill.dataset.filter === category));
      $("[data-count]", pill).textContent = filterTeammates(items, { category: pill.dataset.filter, query }).length;
    }
    $("[data-none]").hidden = shown.size > 0;
    status.textContent = shown.size === 1 ? "1 teammate" : `${shown.size} teammates`;
  }

  for (const pill of pills) {
    pill.addEventListener("click", () => {
      category = pill.dataset.filter;
      apply();
    });
  }
  search.addEventListener("input", apply);
  $("[data-reset]").addEventListener("click", () => {
    category = "all";
    search.value = "";
    apply();
    search.focus();
  });
  if (search.value) apply(); // the browser put the last search back

  const drawer = document.querySelector("[data-drawer]");
  const modal = document.querySelector("[data-modal]");
  const slot = (dialog, name) => $(`[data-slot="${name}"]`, dialog);

  function face(dialog, card, state) {
    const el = document.createElement("span");
    el.dataset.slot = "face";
    el.dataset.face = $("[data-face]", card).dataset.face;
    el.dataset.state = state;
    el.setAttribute("aria-hidden", "true");
    slot(dialog, "face").replaceWith(el);
    mountAll(dialog);
    return el;
  }

  function openDrawer(card) {
    const tag = document.createElement("span");
    tag.className = "uc-tag";
    tag.textContent = $("h2", card.closest("[data-group]")).textContent;
    const local = $(".uc-local", card);
    slot(drawer, "tags").replaceChildren(tag, ...(local ? [local.cloneNode(true)] : []));
    slot(drawer, "name").textContent = $("h3", card).textContent;
    slot(drawer, "detail").replaceChildren($("template", card).content.cloneNode(true));
    face(drawer, card, $("[data-face]", card).dataset.state);
    const link = $("[data-import]", drawer);
    link.href = importLink(card.dataset.teammate);
    link.dataset.for = card.dataset.teammate;
    drawer.showModal();
    $(".uc-dbody", drawer).scrollTop = 0;
  }

  function openImport(card) {
    const slug = card.dataset.teammate;
    const detail = $("template", card).content;
    slot(modal, "name").textContent = $("h3", card).textContent;
    slot(modal, "apps").replaceChildren($('[data-part="apps"]', detail).cloneNode(true));
    slot(modal, "guard").replaceChildren(...[...$('[data-part="guard"]', detail).cloneNode(true).childNodes]);
    const local = $(".uc-local", card);
    if (local) slot(modal, "guard").append(local.cloneNode(true));
    slot(modal, "code").textContent = importCode(slug);
    slot(modal, "copy").textContent = "Copy import code";
    $("[data-open]", modal).href = importLink(slug);
    $("[data-download]", modal).href = `/download/?import=${slug}`;
    const who = face(modal, card, "idle");
    if (drawer.open) drawer.close();
    modal.showModal();
    modal.scrollTop = 0;
    hop(who);
  }

  root.addEventListener("click", (e) => {
    const card = e.target.closest("[data-teammate]");
    if (!card) return;
    if (e.target.closest("[data-how]")) openDrawer(card);
    else if (e.target.closest("[data-import]")) {
      e.preventDefault();
      openImport(card);
    }
  });
  $("[data-import]", drawer).addEventListener("click", (e) => {
    e.preventDefault();
    openImport(document.getElementById(e.currentTarget.dataset.for));
  });
  for (const dialog of [drawer, modal]) {
    dialog.addEventListener("click", (e) => {
      // A click on the dialog itself, outside its box, is a click on the page behind it.
      const r = dialog.getBoundingClientRect();
      const outside = e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      if (e.target.closest("[data-close]") || (e.target === dialog && outside)) dialog.close();
    });
  }

  let reset = 0;
  $("[data-copy-code]", modal).addEventListener("click", async () => {
    const code = slot(modal, "code");
    const label = slot(modal, "copy");
    try {
      await navigator.clipboard.writeText(code.textContent);
      label.textContent = "Copied";
    } catch {
      getSelection().selectAllChildren(code);
      label.textContent = "Press copy on your keyboard";
    }
    clearTimeout(reset);
    reset = setTimeout(() => { label.textContent = "Copy import code"; }, 2000);
  });
}

if (typeof document !== "undefined") {
  const root = document.querySelector("[data-use-cases]");
  if (root) mount(root);
}
