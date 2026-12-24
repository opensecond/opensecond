import { describe, expect, it } from "vitest";
import { PREVIEW_REPORT_HTML } from "@/state/previewFixtures.ts";
import { deriveExportFilename, htmlToMarkdown, sanitizeExportStem } from "./htmlExport.ts";

describe("deriveExportFilename & sanitizeExportStem", () => {
  it("strips .html/.htm cleanly and derives .pdf, .html, and .md filenames", () => {
    expect(deriveExportFilename("retrieval-benchmark-study.html", "pdf")).toBe("retrieval-benchmark-study.pdf");
    expect(deriveExportFilename("retrieval-benchmark-study.html", "html")).toBe("retrieval-benchmark-study.html");
    expect(deriveExportFilename("retrieval-benchmark-study.html", "md")).toBe("retrieval-benchmark-study.md");
    expect(deriveExportFilename("Quarterly.HTM", "md")).toBe("Quarterly.md");
  });

  it("extracts leaf names from paths, strips unsafe characters, and avoids duplicate extensions", () => {
    expect(deriveExportFilename("/reports/2026/study.html", "pdf")).toBe("study.pdf");
    expect(deriveExportFilename("C:\\reports\\2026\\study.htm", "md")).toBe("study.md");
    expect(deriveExportFilename("notes.md", "md")).toBe("notes.md");
    expect(sanitizeExportStem("Q4: Latency / Memory? *v1*")).toBe("Q4- Latency - Memory- -v1");
    expect(deriveExportFilename("   ...   ", "pdf")).toBe("report.pdf");
  });
});

describe("htmlToMarkdown", () => {
  it("converts headings h1-h6 and injects title only when no h1 exists", () => {
    const withoutH1 = "<h2>Overview</h2><h3>Details</h3><h4>Sub</h4><h5>Minor</h5><h6>Foot</h6><p>Body copy.</p>";
    expect(htmlToMarkdown(withoutH1, "Benchmark Report")).toBe(
      "# Benchmark Report\n\n## Overview\n\n### Details\n\n#### Sub\n\n##### Minor\n\n###### Foot\n\nBody copy.",
    );

    const withH1 = "<h1>Existing Title</h1><p>Paragraph text.</p>";
    expect(htmlToMarkdown(withH1, "Existing Title")).toBe("# Existing Title\n\nParagraph text.");
  });

  it("converts inline formatting, line breaks, horizontal rules, links, and images", () => {
    const html = `
      <p>Hello <strong>bold</strong>, <em>italic</em>, <del>old</del>, and <code>inline(x)</code> + <code>a \`b\` c</code>.</p>
      <p>Line one<br/>Line two</p>
      <hr/>
      <p>Read <a href="https://example.com/docs(v1)">the docs</a> or <a href="javascript:alert(1)">unsafe link</a>.</p>
      <p><img src="https://example.com/chart.png" alt="Throughput chart" /> and <img src="data:image/png;base64,AAA" alt="Inline plot" /></p>
    `;
    const md = htmlToMarkdown(html);
    expect(md).toContain("Hello **bold**, *italic*, ~~old~~, and `inline(x)` + ``a `b` c``.");
    expect(md).toContain("Line one  \nLine two");
    expect(md).toContain("\n---\n");
    expect(md).toContain("[the docs](https://example.com/docs%28v1%29)");
    expect(md).toContain("unsafe link");
    expect(md).not.toContain("javascript:");
    expect(md).toContain("![Throughput chart](https://example.com/chart.png)");
    expect(md).toContain("[Image: Inline plot]");
    expect(md).not.toContain("data:image/png");
  });

  it("preserves language tags and triple-backtick escaping in fenced code blocks", () => {
    const html = `
      <pre><code class="language-typescript">const x = 1;\nconsole.log(x);</code></pre>
      <pre data-lang="markdown">\`\`\`ts\ncode()\n\`\`\`</pre>
    `;
    const md = htmlToMarkdown(html);
    expect(md).toContain("```typescript\nconst x = 1;\nconsole.log(x);\n```");
    expect(md).toContain("````markdown\n```ts\ncode()\n```\n````");
  });

  it("converts nested unordered/ordered lists, start offsets, task checkboxes, and nested blockquotes", () => {
    const html = `
      <ol start="3">
        <li>Parent item
          <ul>
            <li>Nested bullet</li>
            <li><input type="checkbox" checked /> Completed check</li>
          </ul>
        </li>
        <li>Second item</li>
      </ol>
      <blockquote>
        <p>Outer quote</p>
        <blockquote><p>Inner quote</p></blockquote>
      </blockquote>
    `;
    const md = htmlToMarkdown(html);
    expect(md).toContain("3. Parent item\n   - Nested bullet\n   - [x] Completed check\n4. Second item");
    expect(md).toContain("> Outer quote\n>\n> > Inner quote");
  });

  it("converts HTML tables to GFM tables with alignments and pipe escaping", () => {
    const html = `
      <table>
        <thead>
          <tr>
            <th align="left">Surface</th>
            <th style="text-align: center">Count</th>
            <th align="right">Notes</th>
          </tr>
        </thead>
        <tbody>
          <tr><td>Split | Pane</td><td>42</td><td><p>Fast</p><p>render</p></td></tr>
        </tbody>
      </table>
    `;
    const md = htmlToMarkdown(html);
    expect(md).toBe(["| Surface | Count | Notes |", "| :--- | :---: | ---: |", "| Split \\| Pane | 42 | Fast render |"].join("\n"));
  });

  it("strips script/style/noscript/template tags and formats SVG/figure notes cleanly", () => {
    const html = `
      <style>body { color: red; }</style>
      <script>window.__secret = "leak";</script>
      <noscript>Enable JavaScript</noscript>
      <template><p>Hidden template</p></template>
      <svg viewBox="0 0 100 40"><title>Request Pipeline</title><text>10ms</text></svg>
      <figure>
        <svg aria-label="Memory Timeline"></svg>
        <figcaption>Heap usage across warm turns</figcaption>
      </figure>
      <figure>
        <img src="https://example.com/arch.png" alt="System diagram" />
        <figcaption>Overview</figcaption>
      </figure>
    `;
    const md = htmlToMarkdown(html);
    expect(md).not.toContain("color: red");
    expect(md).not.toContain("__secret");
    expect(md).not.toContain("Enable JavaScript");
    expect(md).not.toContain("Hidden template");
    expect(md).toContain("[Diagram: Request Pipeline]");
    expect(md).toContain("[Diagram: Memory Timeline]\n\n*Heap usage across warm turns*");
    expect(md).toContain("![System diagram](https://example.com/arch.png)\n\n*Overview*");
  });

  it("renders PREVIEW_REPORT_HTML into structured Markdown without CSS leakage", () => {
    const md = htmlToMarkdown(PREVIEW_REPORT_HTML, "Electron + Rust Runtime Profile");
    expect(md).toContain("# Electron + Rust Runtime Profile");
    expect(md).toContain("1\n\nBrowserWindow");
    expect(md).toContain("| Surface | Mechanism | Status |");
    expect(md).toContain("| Report View | Sandboxed iframe srcDoc inside resizable SplitPane | Verified |");
    expect(md).not.toContain("color-scheme: light dark");
  });
});
