// Where each source file in the repository is published. The docs loader, the research pages and the link rewriter
// all use these, so a Markdown link between two files in the repo always lands on the right page of the site.
import fs from "node:fs";
import path from "node:path";

export const REPO_URL = "https://github.com/opensecond/opensecond";
export const SITE_URL = "https://opensecond.ai";
/** The repository's root: the folder above website/. Found from the working directory, since the build bundles this file. */
export const ROOT = (() => {
  for (let d = process.cwd(); ; d = path.dirname(d)) {
    if (fs.existsSync(path.join(d, "website/astro.config.mjs"))) return d;
    if (path.dirname(d) === d) throw new Error("run the site's build from inside the repository");
  }
})();
export const DOCS_DIR = path.join(ROOT, "docs");
export const RESEARCH_DIR = path.join(ROOT, "research");

/** A path inside docs/ (like `adr/0001-x.md` or `README.md`) to its entry id, which is also its URL path. */
export function docsId(relInDocs) {
  const p = relInDocs.replace(/\\/g, "/").replace(/\.mdx?$/i, "").replace(/(^|\/)README$/i, "").replace(/\/$/, "");
  return p ? `docs/${p.toLowerCase()}` : "docs";
}

/** The page on the site for a file in the repo, or null when it isn't published as a page. */
export function pageFor(absPath) {
  const rel = path.relative(ROOT, absPath).split(path.sep).join("/");
  if (rel.startsWith("..")) return null;
  if (/^docs\/.+\.mdx?$/i.test(rel)) return `/${docsId(rel.slice(5))}/`;
  if (rel === "CONTRIBUTING.md") return "/docs/contributing/";
  if (rel === "research/README.md" || rel === "research") return "/research/";
  if (rel === "research/about.md") return "/research/about/";
  if (rel === "research/how-to-write.md") return "/research/how-to-write/";
  const post = rel.match(/^research\/([^/]+)\/index\.mdx?$/i);
  if (post) return `/research/${post[1]}/`;
  return null;
}

/** Any other file or folder in the repo: its page on GitHub. */
export function githubFor(absPath) {
  const rel = path.relative(ROOT, absPath).split(path.sep).join("/");
  const isDir = fs.existsSync(absPath) && fs.statSync(absPath).isDirectory();
  return `${REPO_URL}/${isDir ? "tree" : "blob"}/main/${rel}`;
}

/** The site's stylesheet version, read from the home page, so the docs link the same cached files it does. */
export function siteVersion() {
  const html = fs.readFileSync(path.join(ROOT, "site/index.html"), "utf8");
  const m = html.match(/\.css\?v=([0-9a-z]+)/i);
  if (!m) throw new Error("site/index.html links no stylesheet with ?v=…");
  return m[1];
}
