// The docs' sidebar. A page in docs/ that isn't listed here still builds and is found by search; list it here to put
// it in the sidebar. `slug` is the file's path in docs/ without `.md`, after `docs/`.
import fs from "node:fs";
import path from "node:path";
import { DOCS_DIR } from "./src/lib/paths.mjs";

const exists = (slug) =>
  slug === "contributing" || [`${slug}.md`, `${slug}.mdx`, `${slug}/README.md`].some((f) => fs.existsSync(path.join(DOCS_DIR, f || "README.md")));
const page = (slug, label) => {
  if (!exists(slug)) {
    console.warn(`sidebar: docs/${slug || "README"}.md doesn't exist, so it's left out`);
    return [];
  }
  return [{ slug: slug ? `docs/${slug}` : "docs", ...(label ? { label } : {}) }];
};
const group = (label, items, extra = {}) => ({ label, ...extra, items: items.flat() });

/** Every page in a folder of docs/, in file-name order, labelled by its first heading. */
const folder = (dir, label = (t) => t) =>
  fs
    .readdirSync(path.join(DOCS_DIR, dir))
    .filter((f) => /\.mdx?$/.test(f) && !/^README\.md$/i.test(f))
    .sort()
    .map((f) => {
      const h1 = fs.readFileSync(path.join(DOCS_DIR, dir, f), "utf8").match(/^#\s+(.+?)\s*$/m)?.[1]?.replace(/`/g, "");
      return { slug: `docs/${dir}/${f.replace(/\.mdx?$/, "").toLowerCase()}`, label: label(h1 ?? f) };
    });

export const sidebar = [
  group("Start here", [page("", "Overview"), page("getting-started", "Getting started"), page("install", "Install"), page("cli", "The command line"), page("nixos", "NixOS and Nix")]),
  group("Using OpenSecond", [page("servers", "Servers and runners"), page("channels", "Channels"), page("tasks", "Tasks and plans"), page("memory", "Memory"), page("connections", "Connections")]),
  group("How it works", [
      page("architecture", "Architecture overview"),
      page("api", "The HTTP and SSE API"),
      page("connect", "How a client picks a route"),
      page("directory", "The account directory"),
      page("relay", "The relay protocol"),
      page("sealed", "Sealed sessions"),
      page("mac-helper", "The Mac helper"),
      page("switch-over", "Switching servers"),
  ]),
  group("Contributing", [page("contributing", "Contributing"), page("writing", "Writing docs and research"), page("releasing", "Releasing")]),
  group("Release notes", [folder("releases")], { collapsed: true }),
  // "ADR 0007: Connectivity: direct routes first…" → "0007 Connectivity", short enough for the sidebar.
  group("Decisions (ADRs)", [page("adr", "All decisions"), folder("adr", (t) => t.replace(/^ADR\s+/i, "").replace(/^(\d+)[.:]?\s*/, "$1 ").replace(/:.*$/, ""))], { collapsed: true }),
];
