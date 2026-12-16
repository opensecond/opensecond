// opensecond.ai: the hand-written pages in ../site, published as they are, with the docs (../docs, by Starlight) and
// the research (../research) built around them in the same Warm Obsidian + Ember system. One build, one deploy: dist/.
import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";
import { unified } from "@astrojs/markdown-remark";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import rehypeMermaid from "rehype-mermaid";
import { remarkOpenSecond } from "./src/plugins/remark-opensecond.mjs";
import { remarkMermaid, rehypeFigures, rehypeReferences } from "./src/plugins/rehype-opensecond.mjs";
import { openSecondSite } from "./src/plugins/site.mjs";
import { REPO_URL, SITE_URL, siteVersion } from "./src/lib/paths.mjs";
import { sidebar } from "./sidebar.mjs";

const v = siteVersion();

// Mermaid diagrams: drawn twice at build time, for light mode and dark mode, in grays only.
const mermaidFont = '"Helvetica Neue", Helvetica, Arial, sans-serif';
const mermaidTheme = {
  light: {
    theme: "base",
    fontFamily: mermaidFont,
    themeVariables: {
      fontFamily: mermaidFont,
      fontSize: "15px",
      background: "#ffffff",
      primaryColor: "#f7f7f8",
      primaryBorderColor: "#d4d4d4",
      primaryTextColor: "#0a0a0a",
      secondaryColor: "#f0f0f2",
      tertiaryColor: "#fafafa",
      lineColor: "#525252",
      textColor: "#0a0a0a",
      noteBkgColor: "#f0f0f2",
      noteBorderColor: "#737373",
      noteTextColor: "#0a0a0a",
      actorBkg: "#f7f7f8",
      actorBorder: "#d4d4d4",
      actorTextColor: "#0a0a0a",
      signalColor: "#262626",
      signalTextColor: "#0a0a0a",
    },
  },
  dark: {
    theme: "base",
    fontFamily: mermaidFont,
    themeVariables: {
      darkMode: true,
      fontFamily: mermaidFont,
      fontSize: "15px",
      background: "#0a0a0a",
      primaryColor: "#171717",
      primaryBorderColor: "#333333",
      primaryTextColor: "#f5f5f5",
      secondaryColor: "#1f1f1f",
      tertiaryColor: "#0a0a0a",
      lineColor: "#a3a3a3",
      textColor: "#f5f5f5",
      noteBkgColor: "#1f1f1f",
      noteBorderColor: "#737373",
      noteTextColor: "#f5f5f5",
      actorBkg: "#171717",
      actorBorder: "#333333",
      actorTextColor: "#f5f5f5",
      signalColor: "#d4d4d4",
      signalTextColor: "#f5f5f5",
    },
  },
};

export default defineConfig({
  site: SITE_URL,
  publicDir: "../site",
  trailingSlash: "always",
  build: { format: "directory" },
  markdown: {
    processor: unified({
      remarkPlugins: [remarkOpenSecond, remarkMermaid, remarkMath],
      rehypePlugins: [
        [rehypeKatex, { strict: false, output: "htmlAndMathml" }],
        [rehypeMermaid, { strategy: "img-svg", mermaidConfig: mermaidTheme.light, dark: mermaidTheme.dark }],
        rehypeFigures,
        rehypeReferences,
      ],
    }),
  },
  integrations: [
    starlight({
      title: "OpenSecond",
      titleDelimiter: "·",
      description: "Install, use and extend OpenSecond, the open-source personal AI agent you run yourself.",
      disable404Route: true,
      favicon: "/favicon.svg",
      editLink: { baseUrl: `${REPO_URL}/edit/main/website/` },
      lastUpdated: true,
      pagination: true,
      credits: false,
      tableOfContents: { minHeadingLevel: 2, maxHeadingLevel: 3 },
      sidebar,
      customCss: ["katex/dist/katex.min.css", "./src/styles/paper.css"],
      head: [
        { tag: "link", attrs: { rel: "stylesheet", href: `/shared/cbase.css?v=${v}` } },
        { tag: "link", attrs: { rel: "stylesheet", href: `/site.css?v=${v}` } },
        { tag: "meta", attrs: { name: "theme-color", content: "#000000" } },
        { tag: "meta", attrs: { property: "og:image", content: `${SITE_URL}/og.png` } },
        { tag: "link", attrs: { rel: "apple-touch-icon", href: "/shared/brand/apple-touch-icon.png" } },
        { tag: "link", attrs: { rel: "alternate", type: "application/rss+xml", title: "OpenSecond research", href: "/research/rss.xml" } },
      ],
      components: {
        Header: "./src/components/Header.astro",
        ThemeProvider: "./src/components/ThemeProvider.astro",
        ThemeSelect: "./src/components/ThemeSelect.astro",
        Footer: "./src/components/Footer.astro",
        PageTitle: "./src/components/PageTitle.astro",
        Sidebar: "./src/components/Sidebar.astro",
        EditLink: "./src/components/EditLink.astro",
        MobileMenuFooter: "./src/components/MobileMenuFooter.astro",
      },
    }),
    openSecondSite(),
  ],
  vite: { build: { assetsInlineLimit: 0 } },
});
