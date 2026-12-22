// The teammates directory, site/use-cases/: what is in the page, and how it behaves in a real browser.
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { filterTeammates, importCode, importLink } from "../../site/shared/use-cases.js";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SITE_DIR = path.join(ROOT, "site");
const html = fs.readFileSync(path.join(SITE_DIR, "use-cases/index.html"), "utf8");
const js = fs.readFileSync(path.join(SITE_DIR, "shared/use-cases.js"), "utf8");
const COUNTS = { home: 6, money: 6, work: 6, code: 6, watching: 6 };
const HEADINGS = ["Life & Home", "Money & Bills", "Work & People", "Building & Code", "Watching & Finding"];
const CATEGORIES = Object.keys(COUNTS);
const FACES = ["sun", "inbox", "calendar", "bills", "travel"];
const LOCAL = [
  "medical-bill-fighter", "subscription-hike-catcher", "school-family-sorter", "return-warranty-catcher",
  "tax-receipt-collector", "missing-refund-chaser", "duplicate-charge-spotter",
];

const cards = [...html.matchAll(/<li class="uc-card" id="([^"]+)" data-teammate="([^"]+)" data-category="([^"]+)" data-keywords="([^"]+)">([\s\S]*?<\/template>)\n<\/li>/g)].map(
  ([, id, slug, category, keywords, body]) => ({ id, slug, category, text: `${body.replace(/<[^>]+>/g, " ")} ${keywords}`, body }),
);

const sitePages = () =>
  fs
    .readdirSync(SITE_DIR, { recursive: true })
    .filter((f) => f.endsWith(".html"))
    .map((rel) => [rel, fs.readFileSync(path.join(SITE_DIR, rel), "utf8")]);

test("use cases: every card is complete, in a known category, and the counts are right", () => {
  assert.equal(cards.length, 30, "30 teammates");
  assert.equal(cards.length, html.match(/data-teammate=/g).length, "every card is well formed");
  assert.equal(new Set(cards.map((c) => c.slug)).size, cards.length, "slugs are unique");
  for (const { id, slug, category, body } of cards) {
    assert.equal(id, slug);
    assert.ok(CATEGORIES.includes(category), `${slug}: category ${category}`);
    assert.ok(FACES.includes(body.match(/data-face="([^"]+)"/)?.[1]), `${slug}: a character`);
    for (const part of ['class="uc-out"', 'class="uc-hi"', 'class="uc-when"', 'class="uc-with"', 'class="uc-lead"', 'data-part="guard"', 'data-part="apps"', 'data-part="asks"', 'class="uc-chat"']) {
      assert.ok(body.includes(part), `${slug}: has ${part}`);
    }
    // The card face: who, when, the headache in a sentence, one Tuesday result, apps and Import.
    // The chat and the rest wait in "See how it works".
    const face = body.slice(0, body.indexOf("<template>"));
    assert.match(face, /<h3><button type="button" class="uc-open" data-how aria-haspopup="dialog">[^<]+<\/button><\/h3>/, `${slug}: the name opens the details`);
    assert.ok(body.match(/class="uc-out">([^<]+)</)[1].length <= 96, `${slug}: a sentence of two lines at most`);
    assert.ok(face.match(/class="uc-hi">[\s\S]*?<span>([^<]+)<\/span><\/p>/)[1].length <= 46, `${slug}: a one-line Tuesday result`);
    assert.match(face, /<span class="uc-how" aria-hidden="true">How it works<\/span>/, `${slug}: the hint is not a second control`);
    assert.equal(face.includes("uc-chat"), false, `${slug}: the chat lives in the details`);
    assert.equal((face.match(/<(?:a|button)\b/g) ?? []).length, 2, `${slug}: two controls, neither inside the other`);
    assert.ok(body.includes(`data-import href="${importLink(slug)}"`), `${slug}: Import works without scripts too`);
    assert.equal(body.includes('class="uc-local"'), LOCAL.includes(slug), `${slug}: Local only badge`);
  }
  for (const id of ["all", ...CATEGORIES]) {
    const count = Number(html.match(new RegExp(`data-filter="${id}">[^<]* <span data-count>(\\d+)<`))?.[1]);
    assert.equal(count, filterTeammates(cards, { category: id }).length, `${id}: count`);
  }
});

test("use cases: filterTeammates narrows by category, by every word, and ignores case and accents", () => {
  const slugs = (opts) => filterTeammates(cards, opts).map((c) => c.slug);
  assert.equal(slugs().length, cards.length);
  for (const category of CATEGORIES) assert.equal(slugs({ category }).length, COUNTS[category], category);
  assert.deepEqual(slugs({ query: "medical" }), ["medical-bill-fighter"]);
  assert.ok(slugs({ query: "GITHUB" }).includes("oncall-alert-triage"));
  assert.ok(slugs({ query: "taxes  receipts" }).includes("tax-receipt-collector"));
  assert.deepEqual(slugs({ query: "mockup" }), ["product-friend"]);
  assert.deepEqual(slugs({ query: "stripe webhook" }), ["dependency-breaking-guard"]);
  assert.deepEqual(slugs({ query: "api key" }).includes("secret-leak-guard"), true);
  assert.deepEqual(slugs({ query: "warranty claim" }), ["return-warranty-catcher"]);
  assert.deepEqual(slugs({ query: "SOW" }), ["scope-creep-catcher"]);
  assert.deepEqual(slugs({ category: "money", query: "double charge" }), ["duplicate-charge-spotter"]);
  assert.deepEqual(slugs({ query: "fáre toronto" }), ["flight-delay-rescue"]);
  assert.deepEqual(slugs({ category: "code", query: "airline" }), []);
  // The words the search box suggests each find something.
  for (const query of ["bills", "school", "flights", "code"]) assert.ok(slugs({ query }).length > 0, query);
  assert.ok(slugs({ query: "school" }).includes("school-family-sorter"));
  assert.ok(slugs({ query: "flights" }).includes("flight-delay-rescue"));
  assert.deepEqual(slugs({ query: "no-such-teammate" }), []);
});

test("use cases: an import carries a name and nothing else", () => {
  assert.equal(importLink("unpaid-invoice-chaser"), "opensecond://import/teammate/unpaid-invoice-chaser");
  assert.equal(importCode("unpaid-invoice-chaser"), "opensecond:teammate/unpaid-invoice-chaser");
  for (const bad of ["", "A", "a b", "a/b", "a?text=hi", "-a", "a--b", "../x"]) {
    assert.throws(() => importLink(bad), TypeError);
    assert.throws(() => importCode(bad), TypeError);
  }
  for (const [link] of html.matchAll(/opensecond:[^"<\s]*/g)) {
    assert.match(link, /^opensecond:\/\/import\/teammate\/[a-z0-9-]+$/);
  }
});

test("use cases: no teammate's prompt or instructions are anywhere in the page or its script", () => {
  const rest = `${html}\n${js}`;
  for (const trace of [/prompt/i, /\binstructions?\b/i, /\byou are (?:an?|the)\b/i, /\bact as\b/i, /\byour (?:role|task|goal) is\b/i, /\{\{|\$\{[a-z_]+\}\}/i, /\bsystem (?:message|text)\b/i]) {
    assert.equal(rest.match(trace)?.[0], undefined, `${trace}`);
  }
  // A recipe is long; everything a card says is a sentence or two.
  for (const { slug, body } of cards) {
    for (const text of body.split(/<[^>]+>/)) assert.ok(text.trim().length <= 170, `${slug}: "${text.slice(0, 50)}…" is ${text.length} characters`);
    assert.equal(/<!--/.test(body), false, `${slug}: no comments`);
  }
});

test("use cases: everything a visitor reads is in plain words", () => {
  // What shows on the page and in the windows: the text between tags, so slugs and search words don't count.
  const words = html.slice(html.indexOf("<main"), html.indexOf("</dialog>", html.indexOf("data-modal"))).replace(/<[^>]+>/g, " ");
  for (const jargon of [/\btriage\b/i, /\bSLA\b/, /\bSOW\b/, /scope creep/i, /\bchurn/i, /tetris/i, /\bEOB\b/, /out-of-network/i, /billing code/i, /deprecat/i, /N\+1/, /itemi[sz]ed/i, /\bdependenc/i, /\bRFP\b/i, /\bworkflow/i, /\btrigger/i, /\bprompt/i]) {
    assert.equal(words.match(jargon)?.[0], undefined, `${jargon}`);
  }
  assert.deepEqual([...html.matchAll(/<h2 id="uc-[a-z]+">([^<]+)<\/h2>/g)].map((m) => m[1].replace("&amp;", "&")), HEADINGS);
  assert.match(html, /placeholder="Search bills, school, flights, code…"/);
});

test("use cases: in the header, the footer and the sitemap, on every page", () => {
  for (const [rel, page] of sitePages()) {
    const header = page.match(/<header class="sn"[\s\S]*?<\/header>/)?.[0] ?? "";
    const keys = [...header.matchAll(/<a data-k="([^"]+)"/g)].map((m) => m[1]);
    assert.deepEqual(keys.slice(0, 3), ["features", "use-cases", "privacy"], `${rel}: header`);
    const footer = page.match(/<footer class="sf"[\s\S]*?<\/footer>/)?.[0] ?? "";
    assert.match(footer, /<h4>Product<\/h4><a href="\/features\/">Features<\/a><a href="\/use-cases\/">/, `${rel}: footer`);
  }
  assert.ok(fs.readFileSync(path.join(SITE_DIR, "sitemap.xml"), "utf8").includes("<loc>https://opensecond.ai/use-cases/</loc>"));
});

test("site/: every link to this site goes to a page, a file, a doc or a redirect that exists", () => {
  const redirects = fs
    .readFileSync(path.join(SITE_DIR, "_redirects"), "utf8")
    .split("\n")
    .filter((l) => l.startsWith("/"))
    .map((l) => l.split(/\s+/)[0]);
  const broken = [];
  let checked = 0;
  for (const [rel, page] of sitePages()) {
    for (const [, href] of page.matchAll(/\s(?:href|src)="([^"]+)"/g)) {
      if (!/^[/#]/.test(href)) continue;
      checked++;
      const { pathname, hash } = new URL(href, `https://opensecond.ai/${rel.replace(/index\.html$/, "")}`);
      let file = path.join(SITE_DIR, pathname, pathname.endsWith("/") ? "index.html" : "");
      if (href.startsWith("#")) file = path.join(SITE_DIR, rel);
      if (!fs.existsSync(file)) {
        const doc = pathname.match(/^\/docs\/(.*?)\/?$/)?.[1];
        const isDoc = doc !== undefined && ["README.md", `${doc}.md`, `${doc}/README.md`].some((f, i) => (i > 0 || doc === "") && fs.existsSync(path.join(ROOT, "docs", f)));
        if (!isDoc && !redirects.includes(pathname)) broken.push(`${rel}: ${href}`);
        continue;
      }
      if (hash.length > 1 && !fs.readFileSync(file, "utf8").includes(`id="${decodeURIComponent(hash.slice(1))}"`)) broken.push(`${rel}: ${href}`);
    }
  }
  assert.ok(checked > 300, `checked ${checked} links`);
  assert.deepEqual(broken, []);
});

// Playwright's Chromium, or the Chrome already on the machine (GitHub's runners have one).
async function launch() {
  let chromium;
  try {
    ({ chromium } = await import("playwright"));
  } catch {
    return null;
  }
  for (const options of [{}, { channel: "chrome" }]) {
    try {
      return await chromium.launch(options);
    } catch {
      /* not installed: try the next one */
    }
  }
  return null;
}

const TYPES = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".ico": "image/x-icon" };

/** site/ as Cloudflare Pages serves it, with the same Content-Security-Policy. */
async function serve() {
  const csp = fs.readFileSync(path.join(SITE_DIR, "_headers"), "utf8").match(/Content-Security-Policy:\s*(.+)/)[1];
  const server = http.createServer((req, res) => {
    const { pathname } = new URL(req.url, "http://site");
    const file = path.join(SITE_DIR, pathname.endsWith("/") ? `${pathname}index.html` : pathname);
    if (!file.startsWith(SITE_DIR) || !fs.existsSync(file)) return res.writeHead(404).end();
    res.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream", "content-security-policy": csp });
    res.end(fs.readFileSync(file));
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { base: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

test("use cases in a browser: filter, search, details and import", async (t) => {
  const browser = await launch();
  if (!browser) return t.skip("no Chromium or Chrome here");
  const site = await serve();
  t.after(async () => {
    await browser.close();
    site.close();
  });

  const open = async (options) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, ...options });
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: site.base });
    const page = await context.newPage();
    const errors = [];
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("request", (r) => !r.url().startsWith(site.base) && !r.url().startsWith("data:") && errors.push(`left the site: ${r.url()}`));
    page.on("response", (r) => r.status() >= 400 && errors.push(`${r.status()} ${r.url()}`));
    await page.goto(`${site.base}/use-cases/`);
    await page.waitForSelector(".uc-card .face svg");
    await page.evaluate(() => document.fonts.ready);
    return { page, errors };
  };

  const { page, errors } = await open({ colorScheme: "light" });
  const shown = () => page.locator("[data-teammate]:visible").evaluateAll((els) => els.map((el) => el.dataset.teammate));
  const count = (id) => page.locator(`[data-filter="${id}"] [data-count]`).textContent();

  // Filter and search, with no page load.
  await page.evaluate(() => { window.sameLoad = true; });
  assert.equal((await shown()).length, cards.length);
  await page.click('[data-filter="code"]');
  assert.deepEqual(await shown(), [
    "product-friend", "oncall-alert-triage", "stale-pr-ci-unblocker", "cloud-bill-watcher", "secret-leak-guard", "dependency-breaking-guard",
  ]);
  assert.equal(await page.getAttribute('[data-filter="code"]', "aria-pressed"), "true");
  assert.equal(await page.getAttribute('[data-filter="all"]', "aria-pressed"), "false");
  assert.equal(await page.locator("[data-group]:visible").count(), 1);
  await page.fill("[data-search]", "medical");
  assert.deepEqual(await shown(), []);
  assert.ok(await page.locator("[data-none]").isVisible());
  assert.equal(await count("home"), "1");
  await page.click('[data-filter="all"]');
  assert.deepEqual(await shown(), ["medical-bill-fighter"]);
  await page.fill("[data-search]", "zzzz");
  await page.click("[data-reset]");
  assert.equal((await shown()).length, cards.length);
  assert.equal(await page.evaluate(() => window.sameLoad), true);

  // Three across on a desktop: every card the same middle size, its name on one line, its sentence in two,
  // its Tuesday result in one, so two full rows fit on a 900px screen.
  assert.equal(await page.locator(".uc-grid").first().evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length), 3);
  for (const [id, height, name, sentence, result] of await page.locator(".uc-card").evaluateAll((els) =>
    els.map((el) => [el.id, ...[el, el.querySelector("h3"), el.querySelector(".uc-out"), el.querySelector(".uc-hi")].map((x) => x.getBoundingClientRect().height)]),
  )) {
    assert.ok(height >= 210 && height <= 235, `${id}: ${height}px tall`);
    assert.ok(name <= 24 && sentence <= 40 && result <= 28, `${id}: name ${name}px, sentence ${sentence}px, result ${result}px`);
  }
  assert.equal(await page.locator(".uc-card").evaluateAll((els) => els.filter((el) => el.getBoundingClientRect().bottom <= innerHeight).length), 6);

  // A click anywhere on a card opens See how it works, then import from there.
  const drawer = page.locator("[data-drawer]");
  const modal = page.locator("[data-modal]");
  await page.locator("#flight-delay-rescue .uc-out").click({ force: true });
  assert.ok(await drawer.isVisible());
  assert.equal(await modal.isVisible(), false);
  assert.match(await drawer.innerText(), /Life & Home[\s\S]*Trip & Flight Helper[\s\S]*A Tuesday with it[\s\S]*When it wakes up[\s\S]*It always asks before[\s\S]*Import teammate/);
  await drawer.locator("[data-import]").click();
  assert.ok(await modal.isVisible());
  assert.equal(await drawer.isVisible(), false);
  assert.equal(await modal.locator("[data-open]").getAttribute("href"), importLink("flight-delay-rescue"));
  await page.keyboard.press("Escape");
  assert.equal(await modal.isVisible(), false);
  // The name is a real button: the keyboard gets there too.
  await page.focus("#medical-bill-fighter .uc-open");
  await page.keyboard.press("Enter");
  assert.match(await drawer.innerText(), /Check My Medical Bills[\s\S]*Local only/);
  await page.keyboard.press("Escape");
  // Import on the card goes straight to the import window.
  await page.click("#product-friend [data-import]");
  assert.ok(await modal.isVisible());
  assert.equal(await drawer.isVisible(), false);
  await page.keyboard.press("Escape");

  // Every card opens its own import window, with an opaque link and code.
  for (const { slug } of cards) {
    await page.click(`#${slug} [data-import]`);
    assert.equal(await modal.locator("[data-open]").getAttribute("href"), `opensecond://import/teammate/${slug}`);
    assert.equal(await modal.locator("code").textContent(), `opensecond:teammate/${slug}`);
    assert.equal(await modal.locator("[data-download]").getAttribute("href"), `/download/?import=${slug}`);
    assert.ok((await modal.locator(".uc-apps li").count()) >= 2, `${slug}: the apps it will ask for`);
    await modal.locator("[data-copy-code]").click();
    await modal.getByText("Copied").waitFor();
    assert.equal(await page.evaluate(() => navigator.clipboard.readText()), `opensecond:teammate/${slug}`);
    await modal.locator("[data-close]").click();
    assert.equal(await modal.isVisible(), false);
  }
  const focused = await page.evaluate(() => document.activeElement.closest("[data-teammate]")?.id);
  assert.equal(focused, cards.at(-1).slug, "closing gives focus back to the card");

  // Morning and Evening, like the rest of the site.
  assert.equal(await page.getAttribute("html", "data-theme"), "light");
  await page.click(".tsw");
  assert.equal(await page.getAttribute("html", "data-theme"), "dark");
  assert.deepEqual(errors, []);

  // Nothing runs off the side, on a phone, a tablet or a desktop, with or without a window open.
  for (const [width, columns] of [[320, 1], [390, 1], [768, 2], [1440, 3]]) {
    const phone = await open(width < 700 ? { viewport: { width, height: 844 }, hasTouch: true, isMobile: true } : { viewport: { width, height: 900 } });
    assert.equal(await phone.page.locator(".uc-grid").first().evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length), columns, `${width}px: ${columns} across`);
    const [bar, find] = await phone.page.locator(".uc-bar, .uc-search").evaluateAll((els) => els.map((el) => el.getBoundingClientRect()));
    assert.ok(find.right <= bar.right - 19 && find.width >= 180, `${width}px: search fits beside or above the pills (${find.width}px wide)`);
    assert.deepEqual(await phone.page.locator(".uc-card, .uc-top, .uc-foot, .uc-with, .uc-out, .uc-hi").evaluateAll((els) => els.filter((el) => el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1).map((el) => el.closest("li").id)), [], `${width}px: nothing cut off inside a card`);
    // Against the phone's own width: innerWidth grows with a page that is too wide.
    const wide = async () => (await phone.page.evaluate(() => document.documentElement.scrollWidth)) - width;
    assert.equal(await wide(), 0, `${width}px`);
    await phone.page.click("#competitor-pricing-radar [data-import]");
    assert.equal(await phone.page.locator("[data-modal]").evaluate((el) => el.scrollWidth - el.clientWidth), 0, `${width}px import window`);
    assert.equal(await wide(), 0, `${width}px with the import window`);
    assert.deepEqual(phone.errors, []);
  }
});
