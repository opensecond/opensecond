// Figures, diagrams and references for the docs.
import path from "node:path";
import rehypeCitation from "rehype-citation";
import { visit, SKIP } from "unist-util-visit";

const el = (tagName, properties, children = []) => ({ type: "element", tagName, properties, children });
const text = (value) => ({ type: "text", value });
const isBlank = (n) => n.type === "text" && !n.value.trim();

/** ```mermaid blocks become <pre class="mermaid"> before the code highlighter sees them; rehype-mermaid draws them. */
export function remarkMermaid() {
  return (tree) => {
    visit(tree, "code", (node, i, parent) => {
      if (node.lang !== "mermaid" || !parent) return;
      parent.children[i] = { type: "mermaidBlock", data: { hName: "pre", hProperties: { className: ["mermaid"] }, hChildren: [text(node.value)] } };
      return SKIP;
    });
  };
}

/**
 * A paragraph holding only an image with a title (`![alt](fig.svg "Caption")`) becomes a numbered figure with that
 * caption. A diagram rendered for light and dark paper becomes one figure holding both, shown by the page's theme.
 */
export function rehypeFigures() {
  return (tree) => {
    let n = 0;
    visit(tree, "element", (node, i, parent) => {
      if (!parent || i === undefined) return;
      if (node.tagName === "picture" && node.properties?.className?.includes?.("mermaid-picture") === false) return;
      if (node.tagName === "picture") {
        const source = node.children.find((c) => c.tagName === "source");
        const img = node.children.find((c) => c.tagName === "img");
        if (!img) return;
        const imgs = [el("img", { ...img.properties, className: ["diagram-light"] })];
        if (source) imgs.push(el("img", { ...img.properties, src: source.properties.srcSet ?? source.properties.srcset, className: ["diagram-dark"] }));
        parent.children[i] = el("span", { className: ["diagram"] }, imgs);
        return SKIP;
      }
      if (node.tagName !== "p") return;
      const kids = node.children.filter((c) => !isBlank(c));
      const img = kids[0]?.type === "element" && kids[0].tagName === "img" ? kids[0] : null;
      const darkImg = kids[1]?.tagName === "img" && kids[1].properties?.dataTheme === "dark" ? kids[1] : null;
      if (!img || kids.length !== (darkImg ? 2 : 1)) return;
      const title = img.properties?.title;
      if (!title) return;
      n += 1;
      const { title: _t, dataTheme: _l, ...props } = img.properties;
      const imgs = [el("img", darkImg ? { ...props, className: ["figure-light"] } : props)];
      if (darkImg) {
        const { title: _d, dataTheme: _dt, ...dprops } = darkImg.properties;
        imgs.push(el("img", { ...dprops, className: ["figure-dark"] }));
      }
      parent.children[i] = el("figure", { id: `figure-${n}` }, [
        ...imgs,
        el("figcaption", {}, [el("span", { className: ["fig-n"] }, [text(`Figure ${n}.`)]), text(` ${title}`)]),
      ]);
      return SKIP;
    });
  };
}

/**
 * Citations from the BibTeX file named by a page's `bibliography` front matter, beside the page: `[@key]` in the text,
 * a numbered reference list at the end under "References".
 */
export function rehypeReferences(options = {}) {
  return async function (tree, file) {
    const fm = file.data?.astro?.frontmatter;
    if (!fm?.bibliography || !file.path) return;
    const transform = rehypeCitation({
      csl: "vancouver",
      linkCitations: true,
      ...options,
      bibliography: fm.bibliography,
      path: path.dirname(file.path),
    });
    await transform.call(this, tree, file);
    // Footnotes first, then the references, as a paper has them.
    const top = tree.children;
    const notes = top.findIndex((n) => n.type === "element" && n.tagName === "section" && "dataFootnotes" in (n.properties ?? {}));
    const footnotes = notes >= 0 ? top.splice(notes, 1)[0] : null;
    const refs = top.findIndex((n) => n.type === "element" && n.properties?.id === "refs");
    if (refs < 0) return;
    // The reference list's web addresses and DOIs, as links.
    visit(top[refs], "text", (node, i, parent) => {
      if (!parent || parent.tagName === "a" || i === undefined) return;
      const parts = node.value.split(/(https?:\/\/[^\s<>"]+[^\s<>".,;)])/);
      if (parts.length === 1) return;
      parent.children.splice(i, 1, ...parts.map((p, k) => (k % 2 ? el("a", { href: p }, [text(p)]) : text(p))).filter((c) => c.type !== "text" || c.value));
      return [SKIP, i + parts.length];
    });
    top.splice(refs, 0, ...(footnotes ? [footnotes] : []), el("h2", { id: "references" }, [text("References")]));
  };
}
