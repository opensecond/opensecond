// After the build: leave out site/README.md (it documents the folder; Pages would serve it), and give the docs and the
// research their own Content-Security-Policy in _headers. The hand-written pages allow scripts from this site only;
// the built pages also run a few small inline scripts (the theme-free parts of Starlight: the search shortcut, the
// sidebar's scroll) and the search's WebAssembly. Each inline script is allowed by its hash, never by 'unsafe-inline'.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { generateReleaseFeeds } from "../lib/releases.mjs";

// /pagefind/ holds the search, whose worker compiles WebAssembly under its own response's policy.
const BUILT = ["/docs/*", "/research/*", "/pagefind/*"];

function walk(dir, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p, out);
    else if (e.name.endsWith(".html")) out.push(p);
  }
  return out;
}

export function openSecondSite() {
  return {
    name: "opensecond-site",
    hooks: {
      "astro:build:done": async ({ dir, logger }) => {
        const out = fileURLToPath(dir);
        fs.rmSync(path.join(out, "README.md"), { force: true });

        await generateReleaseFeeds(out, { logger });

        checkLinks(out, logger);
        checkFormerName(out, logger);

        const hashes = new Set();
        for (const section of ["docs", "research"]) {
          const d = path.join(out, section);
          if (!fs.existsSync(d)) continue;
          for (const file of walk(d)) {
            const html = fs.readFileSync(file, "utf8");
            for (const m of html.matchAll(/<script(?![^>]*\bsrc=)([^>]*)>([\s\S]*?)<\/script>/g)) {
              if (/type="application\/(ld\+)?json"/.test(m[1]) || !m[2].trim()) continue;
              hashes.add(`'sha256-${crypto.createHash("sha256").update(m[2]).digest("base64")}'`);
            }
          }
        }

        const headersFile = path.join(out, "_headers");
        const headers = fs.readFileSync(headersFile, "utf8");
        const base = headers.match(/^\s*Content-Security-Policy:\s*(.+)$/m)?.[1];
        if (!base) throw new Error("_headers has no Content-Security-Policy to start from");
        const csp = base.replace(/script-src ([^;]+)/, (_, s) => `script-src ${s} 'wasm-unsafe-eval' ${[...hashes].sort().join(" ")}`.trimEnd());
        const block = BUILT.map((p) => `${p}\n  ! Content-Security-Policy\n  Content-Security-Policy: ${csp}`).join("\n");
        fs.writeFileSync(headersFile, `${headers.trimEnd()}\n\n# The docs and the research (written by the build: website/src/plugins/site.mjs).\n${block}\n`);
        logger.info(`_headers: ${hashes.size} inline script hashes for ${BUILT.join(", ")}`);
      },
    },
  };
}

/** OpenSecond is by Calico: a built page that still names the former company fails the build. */
function checkFormerName(out, logger) {
  const pages = walk(out);
  const found = pages.filter((file) => /\bsymploc\b/i.test(fs.readFileSync(file, "utf8")));
  if (found.length) {
    for (const file of found) logger.error(`the former company name is on ${path.relative(out, file)}`);
    throw new Error(`${found.length} built page(s) name the former company`);
  }
  logger.info(`name: none of ${pages.length} pages names the former company`);
}

/**
 * Every link and asset on the built pages that stays on this site must land on a file, and a link to a heading on a
 * docs or research page must land on that heading. A broken one fails the build, with the page it's on.
 */
function checkLinks(out, logger) {
  const pages = walk(out);
  const ids = new Map();
  const idsOf = (file) => {
    if (!ids.has(file)) ids.set(file, new Set([...fs.readFileSync(file, "utf8").matchAll(/\sid="([^"]+)"/g)].map((m) => m[1])));
    return ids.get(file);
  };
  const resolve = (p) => {
    const f = path.join(out, decodeURIComponent(p));
    for (const c of [f, path.join(f, "index.html"), `${f}.html`]) if (fs.existsSync(c) && fs.statSync(c).isFile()) return c;
    return null;
  };
  const broken = [];
  for (const file of pages) {
    const rel = `/${path.relative(out, file).split(path.sep).join("/")}`;
    const built = /^\/(docs|research)\//.test(rel);
    const html = fs.readFileSync(file, "utf8").replace(/<script[\s\S]*?<\/script>/g, "");
    for (const m of html.matchAll(/\s(?:href|src)="([^"]+)"/g)) {
      const url = m[1].replace(/&amp;/g, "&");
      if (/^([a-z][a-z0-9+.-]*:|\/\/|data:)/i.test(url)) continue;
      const [pathPart, hash] = url.split("#");
      const target = pathPart === "" ? file : pathPart.startsWith("/") ? resolve(pathPart.split("?")[0]) : resolve(path.posix.join(path.posix.dirname(rel), pathPart.split("?")[0]));
      if (!target) broken.push(`${rel}: ${url}`);
      else if (built && hash && target.endsWith(".html") && !idsOf(target).has(decodeURIComponent(hash))) broken.push(`${rel}: ${url} (no such heading)`);
    }
  }
  if (broken.length) {
    for (const b of broken) logger.error(`broken link on ${b}`);
    throw new Error(`${broken.length} broken link(s) on the built site`);
  }
  logger.info(`links: every link on ${pages.length} pages lands`);
}
