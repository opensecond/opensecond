import fs from "node:fs";
import { defineCollection } from "astro:content";
import { glob, type Loader } from "astro/loaders";
import { docsSchema } from "@astrojs/starlight/schema";
import { DOCS_DIR, ROOT, docsId } from "./lib/paths.mjs";

/** The first `# Heading` of a Markdown file: its title when the front matter has none. */
function h1(filePath: string | undefined): string | undefined {
  if (!filePath) return undefined;
  const src = fs.readFileSync(filePath, "utf8").replace(/^---\n[\s\S]*?\n---\n/, "");
  return src.match(/^#\s+(.+?)\s*#*\s*$/m)?.[1]?.replace(/`/g, "");
}

/**
 * Every Markdown file in docs/, read where it is so it reads the same on GitHub, plus the contributing guide at the
 * root. A file needs no front matter: its first heading is its title.
 */
function repoDocs(): Loader {
  const withTitles = (ctx: Parameters<Loader["load"]>[0]) => ({
    ...ctx,
    parseData: async (p: { id: string; data: Record<string, unknown>; filePath?: string }) =>
      ctx.parseData({ ...p, data: { ...p.data, title: p.data.title ?? h1(p.filePath) ?? p.id } }),
  });
  const docs = glob({ base: DOCS_DIR, pattern: ["**/*.md", "**/*.mdx"], generateId: ({ entry }) => docsId(entry) });
  const contributing = glob({ base: ROOT, pattern: "CONTRIBUTING.md", generateId: () => "docs/contributing" });
  return {
    name: "opensecond-docs",
    load: async (ctx) => {
      await docs.load(withTitles(ctx) as never);
      // The root holds the whole repo: no watcher there, and only this entry is the second loader's to keep or drop.
      const own = new Set(["docs/contributing"]);
      const store = new Proxy(ctx.store, {
        get: (t, k) => {
          if (k === "keys") return () => [...t.keys()].filter((id) => own.has(id));
          const v = Reflect.get(t, k);
          return typeof v === "function" ? v.bind(t) : v;
        },
      });
      await contributing.load({ ...withTitles(ctx), store, watcher: undefined } as never);
    },
  };
}

export const collections = {
  docs: defineCollection({ loader: repoDocs(), schema: docsSchema() }),
};
