// The home page's team, in a real browser: picking someone in the village brings them, and what they're working on, to
// the card. Skipped where Chromium isn't installed (pnpm exec playwright install chromium). website.yml installs it and
// sets BROWSER_TESTS=required, so there a missing browser fails instead.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const SITE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../site");
const HOME = "http://site.test/";
const TYPES = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2" };

const browser = await chromium.launch().catch((error) => {
  if (process.env.BROWSER_TESTS === "required") throw error;
  return null;
});
test.after(() => browser?.close());

async function openHome(options) {
  const page = await browser.newPage(options);
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  await page.route("**/*", (route) => {
    const { pathname } = new URL(route.request().url());
    const file = path.join(SITE_DIR, pathname.endsWith("/") ? `${pathname}index.html` : pathname);
    if (!fs.existsSync(file)) return route.fulfill({ status: 404, body: "" });
    return route.fulfill({ contentType: TYPES[path.extname(file)] ?? "application/octet-stream", body: fs.readFileSync(file) });
  });
  await page.goto(HOME);
  return { page, errors };
}

// Who is at the card, who is in the village, and what the card says.
const scene = (page) =>
  page.evaluate(() => {
    const shown = [...document.querySelectorAll("[data-panel]")].filter((el) => getComputedStyle(el).visibility === "visible");
    return {
      peeking: document.querySelector("[data-talk-face]").dataset.face,
      cards: shown.map((el) => el.dataset.panel),
      text: shown[0].innerText,
      village: [...document.querySelectorAll("[data-agent]")].filter((el) => el.offsetWidth).map((el) => el.dataset.agent).sort(),
      focusInCard: shown[0].contains(document.activeElement),
    };
  });

const TEAM = {
  lead: { face: "sun", says: /gave out three tasks/ },
  coder: { face: "calendar", says: /team billing on\s+feat\/seats/ },
  scout: { face: "travel", says: /tested two new models/ },
  everyday: { face: "inbox", says: /passport expires in 7 weeks/ },
};

for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  test(`picking a teammate swaps who peeks over the card and what it says (${viewport.width}px)`, { skip: !browser && "no Chromium" }, async () => {
    const { page, errors } = await openHome({ viewport });
    const others = (who) => Object.keys(TEAM).filter((name) => name !== who).sort();

    const first = await scene(page);
    assert.deepEqual([first.peeking, first.cards, first.village], ["sun", ["lead"], others("lead")]);

    for (const who of ["coder", "scout", "everyday", "lead"]) {
      await page.click(`[data-agent="${who}"]`);
      const now = await scene(page);
      assert.equal(now.peeking, TEAM[who].face);
      assert.deepEqual(now.cards, [who]);
      assert.match(now.text, TEAM[who].says);
      assert.deepEqual(now.village, others(who), "whoever is at the card has left their spot, and everyone else is back");
      assert.ok(now.focusInCard, "keyboard focus follows them to the card");
    }
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0);
    assert.deepEqual(errors, []);
    await page.close();
  });
}

test("a teammate answers back, works from the keyboard, and their pill keeps the news", { skip: !browser && "no Chromium" }, async () => {
  const { page, errors } = await openHome({ viewport: { width: 1440, height: 900 }, reducedMotion: "reduce" });
  await page.focus('[data-agent="coder"]');
  await page.keyboard.press("Enter");
  await page.click("text=View diff");
  assert.match((await scene(page)).text, /9 files, 412 new lines/);
  await page.click("text=Merge PR");
  assert.match((await scene(page)).text, /Merged\./);
  assert.equal(await page.getAttribute("[data-talk-face]", "data-state"), "done");

  await page.click('[data-agent="scout"]');
  assert.equal(await page.innerText('[data-agent="coder"] [data-pill]'), "Billing merged");
  await page.click('[data-agent="coder"]');
  assert.match((await scene(page)).text, /Merged\./, "the answer is still there when you come back");
  await page.click("text=Ask me again >> visible=true");
  assert.match((await scene(page)).text, /Ready to merge\?/);

  await page.click('[data-agent="lead"]');
  await page.click("text=Review all 3");
  assert.deepEqual((await scene(page)).cards, ["coder"], "reviewing starts with the first task");
  assert.deepEqual(errors, []);
  await page.close();
});
