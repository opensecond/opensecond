import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import vm from "node:vm";
import { fileURLToPath } from "node:url";
import { filterPlugins } from "../../site/shared/plugins.js";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SITE_DIR = path.join(ROOT, "site");
const WEBSITE_DIR = path.join(ROOT, "website");

function walkFiles(dir, ext, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkFiles(full, ext, out);
    else if (entry.name.endsWith(ext)) out.push(full);
  }
  return out;
}

test("plugins catalog schema, canonical IDs, logos, and deep links are valid", () => {
  const catalogPath = path.join(SITE_DIR, "plugins/catalog.json");
  const raw = fs.readFileSync(catalogPath, "utf8");
  const catalog = JSON.parse(raw);

  assert.equal(catalog.version, 1);
  assert.equal(catalog.deepLinkBase, "opensecond://plugin/");
  assert.equal(catalog.hubDeepLink, "opensecond://plugins");
  assert.deepEqual(
    catalog.categories.map((c) => c.id),
    ["all", "builtin", "mcp"],
  );
  assert.ok(Array.isArray(catalog.items));
  assert.equal(catalog.items.length, 15);

  const builtinIds = catalog.items.filter((i) => i.kind === "builtin").map((i) => i.id);
  const mcpIds = catalog.items.filter((i) => i.kind === "mcp").map((i) => i.id);

  assert.deepEqual(builtinIds, [
    "whatsapp",
    "gmail",
    "slack",
    "calendar",
    "chrome",
    "mac",
    "runners",
  ]);
  assert.deepEqual(mcpIds, [
    "github",
    "linear",
    "notion",
    "filesystem",
    "postgres",
    "brave-search",
    "bunyan-memory",
    "custom-mcp",
  ]);

  const seen = new Set();
  for (const item of catalog.items) {
    assert.ok(!seen.has(item.id), `Duplicate id: ${item.id}`);
    seen.add(item.id);
    for (const key of ["id", "kind", "name", "category", "tagline", "description", "setup", "actionLabel", "deepLink"]) {
      assert.equal(typeof item[key], "string", `${item.id}.${key} must be a string`);
      assert.ok(item[key].trim().length > 0, `${item.id}.${key} must be non-empty`);
    }
    assert.equal(item.deepLink, `opensecond://plugin/${item.id}`);
    assert.ok(!item.deepLink.includes("opensecond://connect"));
    assert.ok(Array.isArray(item.keywords) && item.keywords.length > 0);
    if (item.logo) {
      const logoFile = path.join(SITE_DIR, item.logo.replace(/^\//, ""));
      assert.ok(fs.existsSync(logoFile), `Missing logo asset: ${item.logo}`);
    }
    if (item.logoDark) {
      const darkFile = path.join(SITE_DIR, item.logoDark.replace(/^\//, ""));
      assert.ok(fs.existsSync(darkFile), `Missing dark logo asset: ${item.logoDark}`);
    }
  }
});

test("filterPlugins handles search queries and category tabs", () => {
  const catalog = JSON.parse(fs.readFileSync(path.join(SITE_DIR, "plugins/catalog.json"), "utf8"));
  const items = catalog.items;

  assert.equal(filterPlugins(items, { kind: "all" }).length, 15);
  assert.equal(filterPlugins(items, { kind: "builtin" }).length, 7);
  assert.equal(filterPlugins(items, { kind: "mcp" }).length, 8);

  const wa = filterPlugins(items, { query: "whatsapp" });
  assert.ok(wa.length >= 1);
  assert.equal(wa[0].id, "whatsapp");

  const sql = filterPlugins(items, { query: "sql" });
  assert.ok(sql.some((it) => it.id === "postgres"));

  const mcp = filterPlugins(items, { query: "mcp" });
  assert.ok(mcp.some((it) => it.id === "custom-mcp"));

  assert.deepEqual(filterPlugins(items, { query: "does-not-exist-anywhere" }), []);
});

test("site HTML enforces strict CSP, Direction 4 dark default, OpenSecond branding, and consistent ?v= hashes", () => {
  const headers = fs.readFileSync(path.join(SITE_DIR, "_headers"), "utf8");
  const cspLine = headers.match(/^\s*Content-Security-Policy:\s*(.+)$/m)?.[1];
  assert.ok(cspLine, "_headers must define Content-Security-Policy");
  assert.ok(cspLine.includes("script-src 'self'"));
  assert.ok(!cspLine.includes("script-src 'self' 'unsafe-inline'"));
  assert.ok(cspLine.includes("form-action 'none'"));

  const htmlFiles = walkFiles(SITE_DIR, ".html");
  assert.ok(htmlFiles.length >= 7);

  const hashes = new Set();
  for (const file of htmlFiles) {
    const html = fs.readFileSync(file, "utf8");
    const rel = path.relative(SITE_DIR, file);
    const inlineScripts = [...html.matchAll(/<script(?![^>]*\bsrc=)([^>]*)>([\s\S]*?)<\/script>/gi)];
    assert.equal(inlineScripts.length, 0, `${rel} must not contain inline <script> blocks`);
    assert.equal(/\son[a-z]+\s*=/i.test(html), false, `${rel} must not contain inline event attributes`);
    assert.ok(html.includes('data-theme="dark"'), `${rel} must default to data-theme="dark"`);
    // The hand-written pages show the mark as images, the marketing pages (shared/web.css) draw it inline.
    const mark = (html.includes("mark.svg") && html.includes("mark-light.svg")) || html.includes("M14 -35A35 35 0 0 1 14 35");
    assert.ok(mark, `${rel} must show the OpenSecond mark`);

    for (const m of html.matchAll(/\?v=([0-9a-f]+)/gi)) {
      hashes.add(m[1]);
    }
  }

  for (const file of walkFiles(SITE_DIR, ".js")) {
    const js = fs.readFileSync(file, "utf8");
    for (const m of js.matchAll(/\?v=([0-9a-f]+)/gi)) {
      hashes.add(m[1]);
    }
  }
  assert.equal(hashes.size, 1, `Expected one consistent ?v= asset hash across site/, got: ${[...hashes].join(", ")}`);

  for (const assetPath of [
    "shared/brand/mark.svg",
    "shared/brand/mark-light.svg",
    "shared/brand/favicon.svg",
    "shared/brand/orb.svg",
    "shared/brand/orb.png",
    "shared/brand/apple-touch-icon.png",
    "favicon.ico",
    "favicon.svg",
    "apple-touch-icon.png",
    "og.png",
  ]) {
    assert.ok(fs.existsSync(path.join(SITE_DIR, assetPath)), `Missing brand asset: ${assetPath}`);
  }

  const indexHtml = fs.readFileSync(path.join(SITE_DIR, "index.html"), "utf8");
  assert.equal(/<form[\s>]/i.test(indexHtml), false, "site/index.html must not use <form> under form-action 'none'");
  assert.ok(indexHtml.includes("web.css?v="));
  assert.ok(indexHtml.includes("data-dl-button"));
  assert.ok(indexHtml.includes("https://github.com/opensecond/opensecond"));
  assert.ok(indexHtml.includes("/download/"));
  assert.ok(indexHtml.includes("/docs/"));
  assert.ok(indexHtml.includes('href="https://opensecond.github.io/">Research</a>'));
  assert.ok(indexHtml.includes('href="/apps/"'));
  assert.ok(!indexHtml.includes("opensecond://connect"));

  // The full list of apps and tools, with its search and filters, lives on /apps/.
  const appsHtml = fs.readFileSync(path.join(SITE_DIR, "apps/index.html"), "utf8");
  assert.equal(/<form[\s>]/i.test(appsHtml), false, "site/apps/index.html must not use <form> under form-action 'none'");
  assert.ok(appsHtml.includes("data-plugins"));
  assert.ok(appsHtml.includes("data-plugin-search"));
  assert.ok(appsHtml.includes('data-plugin-tab="all"'));
  assert.ok(appsHtml.includes('data-plugin-tab="builtin"'));
  assert.ok(appsHtml.includes('data-plugin-tab="mcp"'));
  assert.ok(appsHtml.includes("opensecond://plugins"));
  assert.ok(appsHtml.includes("/shared/plugins.js?v="));
  assert.ok(!appsHtml.includes("opensecond://connect"));

  const pluginsJs = fs.readFileSync(path.join(SITE_DIR, "shared/plugins.js"), "utf8");
  assert.ok(!pluginsJs.includes("opensecond://connect"));
});

test("every page's header links Docs and Download, and the download page keeps what links point at", () => {
  for (const file of walkFiles(SITE_DIR, ".html")) {
    const rel = path.relative(SITE_DIR, file);
    const header = fs.readFileSync(file, "utf8").match(/<header[\s\S]*?<\/header>/)?.[0] ?? "";
    assert.match(header, /href="\/docs\/"/, `${rel}: header links Docs`);
    assert.match(header, /href="\/download\/"/, `${rel}: header links Download`);
  }
  const download = fs.readFileSync(path.join(SITE_DIR, "download/index.html"), "utf8");
  for (const hook of ['id="check-download"', 'id="mobile"', "SHA256SUMS", "minisign", "data-mobile-card", "data-mobile-android", "data-mobile-ios-slot", "data-dl-button"]) {
    assert.ok(download.includes(hook), `download page keeps ${hook}`);
  }
});

test("marketing pages load nothing from other sites, and every file they name is in site/", () => {
  for (const page of ["index.html", "features/index.html", "security/index.html", "pricing/index.html", "download/index.html"]) {
    const html = fs.readFileSync(path.join(SITE_DIR, page), "utf8");
    assert.equal(/(?:src=|url\()["']?https?:/i.test(html), false, `${page} loads only from this site (CSP)`);
    for (const [, ref] of html.matchAll(/(?:src="|url\()(\/[^"?)]+)/g)) {
      assert.ok(fs.existsSync(path.join(SITE_DIR, ref)), `${page}: ${ref} exists`);
    }
    assert.ok(!/guess/i.test(html), `${page}: no design-review notes`);
  }
});

// Runs site/shared/oauth.js against a page at `search`, with just the DOM it touches.
function runOauthPage(search) {
  const el = () => ({ hidden: true, href: "#" });
  const okEls = [el(), el(), el()];
  const openLink = el();
  const none = el();
  const replaced = [];
  const history = [];
  const document = {
    querySelectorAll: (sel) => (sel === "[data-oauth-ok]" ? okEls : sel === "[data-oauth-open]" ? [openLink] : []),
    querySelector: (sel) => (sel === "[data-oauth-none]" ? none : null),
  };
  const location = { search, pathname: "/oauth/callback/", replace: (url) => replaced.push(url) };
  const source = fs.readFileSync(path.join(SITE_DIR, "shared/oauth.js"), "utf8");
  vm.runInNewContext(source, {
    URLSearchParams,
    document,
    location,
    history: { replaceState: (_s, _t, url) => history.push(url) },
  });
  return { okEls, openLink, none, replaced, history };
}

test("/oauth/callback hands a desktop sign-in's answer on to the app, unchanged, and drops it from the address bar", () => {
  const page = runOauthPage("?code=example-code&state=example-state&iss=https%3A%2F%2Fclerk.opensecond.ai");
  const target = "opensecond://oauth/callback?code=example-code&state=example-state&iss=https%3A%2F%2Fclerk.opensecond.ai";
  assert.deepEqual(page.replaced, [target]);
  assert.equal(page.openLink.href, target);
  assert.ok(page.okEls.every((e) => e.hidden === false));
  assert.equal(page.none.hidden, true);
  assert.deepEqual(page.history, ["/oauth/callback/"]);

  assert.deepEqual(runOauthPage("?error=access_denied&state=example-state").replaced, [
    "opensecond://oauth/callback?error=access_denied&state=example-state",
  ]);

  for (const search of ["", "?code=example-code", "?state=only"]) {
    const stray = runOauthPage(search);
    assert.deepEqual(stray.replaced, [], `no hand-off for ${JSON.stringify(search)}`);
    assert.equal(stray.none.hidden, false);
  }

  const headers = fs.readFileSync(path.join(SITE_DIR, "_headers"), "utf8");
  const block = headers.split(/\n(?=\S)/).find((b) => b.startsWith("/oauth/*"));
  assert.ok(block?.includes("Referrer-Policy: no-referrer"));
  assert.ok(block?.includes("Cache-Control: no-store"));
});

test("site/ carries the OpenSecond name only: no Emberhut, Ember or hut leftovers outside legacy release-asset prefixes", () => {
  // Releases published before the rename still name their files Emberhut-* / emberhut-server-*, so download.js keeps
  // those prefixes. Third-party logos in shared/logos/ are left as each brand publishes them.
  const legacyPrefixes = /"(Emberhut-|emberhut-server-|emberhut-)"/g;
  const leftovers = [];
  for (const ext of [".html", ".js", ".json", ".css", ".md", ".svg", ".txt", ".xml", "_headers"]) {
    for (const file of walkFiles(SITE_DIR, ext)) {
      const rel = path.relative(SITE_DIR, file);
      let text = fs.readFileSync(file, "utf8");
      if (rel === path.join("shared", "download.js")) text = text.replace(legacyPrefixes, "");
      for (const [i, line] of text.split("\n").entries()) {
        if (/emberhut|\bember\b|--ember|\bhuts?\b/i.test(line)) leftovers.push(`${rel}:${i + 1}`);
      }
    }
  }
  assert.deepEqual(leftovers, []);
});

test("site/ is monochrome: no orange or warm-beige colours in its pages, styles, scripts or brand files", () => {
  const warm = /#(d4713b|b5561f|a9542a|96461a|fed7aa|ffedd5|faf9f6|f5f4f0|efede8|eb9862|faf6ee)\b/i;
  const leftovers = [];
  for (const ext of [".html", ".js", ".css", ".svg"]) {
    for (const file of walkFiles(SITE_DIR, ext)) {
      const rel = path.relative(SITE_DIR, file);
      if (rel.startsWith(path.join("shared", "logos"))) continue;
      for (const [i, line] of fs.readFileSync(file, "utf8").split("\n").entries()) {
        if (warm.test(line)) leftovers.push(`${rel}:${i + 1}`);
      }
    }
  }
  for (const rel of ["website/src/styles/paper.css", "website/astro.config.mjs"]) {
    for (const [i, line] of fs.readFileSync(path.join(ROOT, rel), "utf8").split("\n").entries()) {
      if (warm.test(line) || /--ember/.test(line)) leftovers.push(`${rel}:${i + 1}`);
    }
  }
  assert.deepEqual(leftovers, []);
});

test("docs pages that moved redirect to their new address, and nothing links to the old one", () => {
  const moved = { huts: "servers", rooms: "channels" };
  const rules = fs
    .readFileSync(path.join(SITE_DIR, "_redirects"), "utf8")
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"))
    .map((l) => l.split(/\s+/));
  for (const rule of rules) assert.equal(rule.length, 3, `a redirect is "from to status": ${rule.join(" ")}`);
  const to = new Map(rules.map(([from, target, status]) => [from, `${target} ${status}`]));
  const docsDir = path.join(ROOT, "docs");
  const sidebar = fs.readFileSync(path.join(ROOT, "website/sidebar.mjs"), "utf8");
  for (const [old, now] of Object.entries(moved)) {
    for (const from of [`/docs/${old}`, `/docs/${old}/`, `/docs/${old}/*`]) assert.equal(to.get(from), `/docs/${now}/ 302`, from);
    assert.ok(fs.existsSync(path.join(docsDir, `${now}.md`)), `docs/${now}.md exists`);
    assert.ok(!fs.existsSync(path.join(docsDir, `${old}.md`)), `docs/${old}.md is gone`);
    assert.ok(sidebar.includes(`page("${now}",`), `the sidebar lists docs/${now}`);
    assert.ok(!sidebar.includes(`page("${old}",`), `the sidebar no longer lists docs/${old}`);
  }
  // Release notes and ADRs are a record of their day and keep the links they had.
  const stale = new RegExp(`(?:\\(|/docs/)(?:\\.\\./)?(?:${Object.keys(moved).join("|")})(?:\\.md|/)`);
  const leftovers = [];
  const files = [path.join(ROOT, "README.md"), ...walkFiles(docsDir, ".md").filter((f) => !/[/\\](releases|adr)[/\\]/.test(f))];
  for (const ext of [".html", ".js"]) files.push(...walkFiles(SITE_DIR, ext));
  for (const file of files) {
    for (const [i, line] of fs.readFileSync(file, "utf8").split("\n").entries()) {
      if (stale.test(line)) leftovers.push(`${path.relative(ROOT, file)}:${i + 1}`);
    }
  }
  assert.deepEqual(leftovers, []);
});

test("opensecond.ai credits Calico: the About page, the docs header and footer, and the license", () => {
  const about = fs.readFileSync(path.join(ROOT, "research/about.md"), "utf8");
  assert.ok(about.includes("OpenSecond is a research project by Calico, built in the open."), "research/about.md credits Calico");
  const header = fs.readFileSync(path.join(ROOT, "website/src/components/Header.astro"), "utf8");
  assert.ok(header.includes(">by Calico<"), "the docs header says by Calico");
  const footer = fs.readFileSync(path.join(ROOT, "website/src/components/SiteFooter.astro"), "utf8");
  assert.ok(footer.includes("© 2026 Calico Technologies Inc. Free for personal &amp; non-commercial use under PolyForm Noncommercial 1.0.0."), "the docs footer credits Calico");
  const license = fs.readFileSync(path.join(ROOT, "LICENSE"), "utf8");
  assert.ok(license.includes("PolyForm Noncommercial License 1.0.0"), "LICENSE uses PolyForm Noncommercial License 1.0.0");
  assert.ok(license.includes("Copyright (c) 2026 Calico Technologies Inc."), "LICENSE names Calico Technologies Inc.");

  // After `pnpm --dir website build`, every built docs page carries the same header and footer.
  const dist = path.join(ROOT, "website/dist");
  if (!fs.existsSync(dist)) return;
  const built = walkFiles(path.join(dist, "docs"), ".html");
  assert.ok(built.length > 0);
  for (const file of built) {
    const html = fs.readFileSync(file, "utf8");
    const rel = path.relative(dist, file);
    if (!html.includes('class="eh-header"')) continue; // redirect stubs
    assert.ok(html.includes(">by Calico<"), `${rel}: header says by Calico`);
    assert.ok(html.includes("© 2026 Calico Technologies Inc."), `${rel}: footer credits Calico`);
  }
});

test("research: every link goes to its own site, and /research/ redirects there", () => {
  const research = "https://opensecond.github.io/";
  const researchLinks = (page) => [...page.matchAll(/<a\b[^>]*\bhref="([^"]*)"[^>]*>\s*Research\s*<\/a>/g)].map((m) => m[1]);
  let linked = 0;
  for (const file of walkFiles(SITE_DIR, ".html")) {
    const page = fs.readFileSync(file, "utf8");
    const rel = path.relative(SITE_DIR, file);
    assert.ok(!/href="\/research[/"]/.test(page), `${rel}: no link to /research/`);
    for (const href of researchLinks(page)) {
      assert.equal(href, research, `${rel}: the Research link goes to the research site`);
      linked++;
    }
  }
  assert.ok(linked >= 12, `every site page footer links Research (${linked})`);
  for (const name of ["Header.astro", "Sidebar.astro", "SiteFooter.astro"]) {
    const component = fs.readFileSync(path.join(WEBSITE_DIR, "src/components", name), "utf8");
    assert.ok(component.includes(`href="${research}">Research</a>`), `${name} links the research site`);
    assert.ok(!component.includes('href="/research/"'), `${name}: no link to /research/`);
  }
  assert.ok(!fs.readFileSync(path.join(SITE_DIR, "sitemap.xml"), "utf8").includes("/research"));
  // Cloudflare Pages serves a file before a redirect, so nothing may be built under /research/.
  assert.ok(!fs.existsSync(path.join(WEBSITE_DIR, "src/pages/research")));
  const dist = path.join(WEBSITE_DIR, "dist");
  if (fs.existsSync(dist)) {
    assert.ok(!fs.existsSync(path.join(dist, "research")), "dist/research/ is not built");
    for (const file of walkFiles(dist, ".html")) {
      const page = fs.readFileSync(file, "utf8");
      assert.ok(!/href="(?:https:\/\/opensecond\.ai)?\/research[/"]/.test(page), `dist/${path.relative(dist, file)}: no link to /research/`);
      for (const href of researchLinks(page)) assert.equal(href, research, `dist/${path.relative(dist, file)}: Research link`);
    }
    assert.equal(fs.readFileSync(path.join(dist, "_redirects"), "utf8"), fs.readFileSync(path.join(SITE_DIR, "_redirects"), "utf8"));
  }

  const rules = fs
    .readFileSync(path.join(SITE_DIR, "_redirects"), "utf8")
    .split("\n")
    .filter((l) => l.trim() && !l.startsWith("#"))
    .map((l) => l.trim().split(/\s+/))
    .filter(([from]) => from.startsWith("/research"));
  assert.deepEqual(rules, [
    ["/research", research, "302"],
    ["/research/", research, "302"],
    ["/research/*", research, "302"],
  ]);
});
