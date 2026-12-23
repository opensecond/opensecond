import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider } from "@/design-system/index.ts";
import { LiveTurnView } from "@/features/chat/LiveTurnView.tsx";
import { Markdown } from "./Markdown.tsx";
import { sanitizeKatexHtml } from "./markdownMath.ts";

afterEach(() => {
  cleanup();
});

describe("Desktop Markdown KaTeX rendering", () => {
  it("renders inline math including fractions and inline paren delimiters", () => {
    const { container } = render(<Markdown source={String.raw`The factor is $\frac{19}{81}$ and also \(x^2 + y^2 = z^2\).`} />);

    const inlines = container.querySelectorAll('[data-math="inline"]');
    expect(inlines).toHaveLength(2);
    expect(container.querySelectorAll(".katex")).toHaveLength(2);
    expect(container.querySelectorAll("mfrac").length).toBeGreaterThanOrEqual(1);
    expect(container.querySelectorAll(".katex-error")).toHaveLength(0);
  });

  it("renders single-line and multi-line display math with $$ and \\[ \\]", () => {
    const formula = String.raw`$$R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$$`;
    const multi = [String.raw`\[`, String.raw`\sum_{i=1}^{n} x_i = \int_{0}^{\infty} e^{-x^2}\,dx`, String.raw`\]`].join("\n");

    const { container } = render(<Markdown source={`${formula}\n\n${multi}`} />);

    const displays = container.querySelectorAll('[data-math="display"].eh-math-display');
    expect(displays).toHaveLength(2);
    expect(container.querySelectorAll(".katex-display")).toHaveLength(2);
    expect(container.querySelectorAll(".katex-error")).toHaveLength(0);
  });

  it("splits display math out of paragraphs so no div is nested inside a p tag", () => {
    const md = String.raw`The retention equation is:
$$R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$$
followed by prose.`;
    const { container } = render(<Markdown source={md} />);

    expect(container.querySelectorAll("p div")).toHaveLength(0);
    expect(container.querySelectorAll('[data-math="display"]')).toHaveLength(1);
    expect(container.textContent).toContain("The retention equation is:");
    expect(container.textContent).toContain("followed by prose.");
  });

  it("supports math inside lists, headings, blockquotes, tables, bold, and ignores task-ref pattern inside math", () => {
    const md = [
      String.raw`## Growth $e^x$`,
      String.raw`- Step **$\alpha_1$** and T-42`,
      String.raw`> Quote with $\beta_2$`,
      "",
      String.raw`| Metric | Formula |`,
      String.raw`| --- | --- |`,
      String.raw`| Decay | $\frac{19}{81}$ |`,
      "",
      String.raw`Inside math $T-42$ stays math, outside T-42 links.`,
    ].join("\n");

    const { container } = render(<Markdown source={md} taskRefs onOpenLink={vi.fn()} />);

    expect(container.querySelectorAll(".katex")).toHaveLength(5);
    expect(container.querySelectorAll('[data-testid="task-ref-42"]')).toHaveLength(2);
  });

  it("never misparses currency values or spaced dollar signs as math", () => {
    const currencyCases = [
      "Only $50 left.",
      "Save between $200 and $50 off today.",
      "Salary range is $8k-$10k or $8k to $10k.",
      "Quoted in US$50 and CA$20.",
      "Totals: $50 + $100 = $150.",
      "Spaces around $ 5 + 5 $ or trailing space $5 + 5 $.",
      "Cost is $50; check `$HOME` path.",
    ];

    for (const sample of currencyCases) {
      const { container } = render(<Markdown source={sample} />);
      expect(container.querySelectorAll(".katex"), sample).toHaveLength(0);
      expect(container.querySelectorAll("[data-math]"), sample).toHaveLength(0);
      cleanup();
    }

    const mixed = String.raw`The budget is $50 and the ratio is $\frac{19}{81}$.`;
    const { container } = render(<Markdown source={mixed} />);
    expect(container.querySelectorAll(".katex")).toHaveLength(1);
    expect(container.textContent).toContain("The budget is $50 and the ratio is");
  });

  it("never parses math inside fenced, indented, or inline code spans", () => {
    const md = [
      "```latex",
      String.raw`$\frac{19}{81}$`,
      String.raw`$$R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$$`,
      "```",
      "",
      "~~~",
      String.raw`\[x^2 + y^2\]`,
      "~~~",
      "",
      String.raw`    $$a^2 + b^2$$`,
      "",
      String.raw`Inline code ` + "`$\\frac{19}{81}$`" + String.raw` and double tick ` + "``$$x^2$$``.",
    ].join("\n");

    const { container } = render(<Markdown source={md} />);
    expect(container.querySelectorAll(".katex")).toHaveLength(0);
    expect(container.querySelectorAll("[data-math]")).toHaveLength(0);
    expect(container.textContent).toContain(String.raw`$\frac{19}{81}$`);
    expect(container.textContent).toContain("$$a^2 + b^2$$");
  });

  it("keeps unclosed streaming delimiters as plain text without error flashes and upgrades cleanly once closed", () => {
    for (const [partial, expectedFragment] of [
      [String.raw`Computing $\frac{19}{`, String.raw`$\frac{19}{`],
      [String.raw`$$R(t, S) = \left(1 + \frac{19}{81}`, String.raw`$$R(t, S)`],
      [String.raw`Inline \(x^2 + `, "x^2 +"],
      [String.raw`\[\sum_{i=1}^n`, String.raw`\sum_{i=1}^n`],
    ] as const) {
      const { container } = render(<Markdown source={partial} />);
      expect(container.querySelectorAll(".katex"), partial).toHaveLength(0);
      expect(container.querySelectorAll(".katex-error"), partial).toHaveLength(0);
      expect(container.textContent, partial).toContain(expectedFragment);
      cleanup();
    }

    const startedAt = new Date().toISOString();
    const { container, rerender } = render(
      <ThemeProvider initialReducedMotion={true}>
        <LiveTurnView
          streamRaw
          onOpenLink={vi.fn()}
          live={{ turn: 1, doing: "Writing…", startedAt, text: String.raw`$$R(t, S) = \left(1 + \frac{19}{81}` }}
        />
      </ThemeProvider>,
    );
    expect(container.querySelectorAll(".katex")).toHaveLength(0);
    expect(container.querySelectorAll(".katex-error")).toHaveLength(0);

    rerender(
      <ThemeProvider initialReducedMotion={true}>
        <LiveTurnView
          streamRaw
          onOpenLink={vi.fn()}
          live={{
            turn: 1,
            doing: "Writing…",
            startedAt,
            text: String.raw`$$R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$$`,
          }}
        />
      </ThemeProvider>,
    );
    expect(container.querySelectorAll('[data-math="display"] .katex')).toHaveLength(1);
    expect(container.querySelectorAll(".katex-error")).toHaveLength(0);
  });

  it("handles invalid LaTeX gracefully without throwing or harsh inline red color", () => {
    const { container } = render(<Markdown source={String.raw`$\invalidcommand{x}$ and $$\frac{1}{$$`} />);
    expect(container.textContent).toContain(String.raw`\invalidcommand`);
    expect(container.innerHTML).not.toContain("#cc0000");
  });

  it("blocks XSS payloads in Markdown math and in the DOM allowlist sanitizer", () => {
    const xssMarkdown = [
      String.raw`$\text{<script>alert(1)</script>}$`,
      String.raw`$\href{javascript:alert(1)}{click}$`,
      String.raw`$\url{javascript:alert(1)}$`,
      String.raw`$\htmlData{x=1}{<img src=x onerror=alert(1)>}$`,
      String.raw`$$<img src=x onerror=alert(1)>$$`,
      String.raw`$\includegraphics{https://example.com/pixel.png}$`,
    ].join("\n\n");

    const { container } = render(<Markdown source={xssMarkdown} />);
    expect(container.querySelectorAll("script, iframe, a, img, object, embed, style")).toHaveLength(0);
    for (const el of Array.from(container.querySelectorAll("*"))) {
      for (const attr of Array.from(el.attributes)) {
        expect(attr.name).not.toMatch(/^on/i);
        expect(attr.value).not.toMatch(/javascript:|vbscript:/i);
      }
    }

    const dirty = [
      `<span class="katex" onclick="alert(1)" style="color:red;background:url(javascript:alert(1))">ok</span>`,
      `<script>alert(1)</script>`,
      `<iframe src="https://example.com"></iframe>`,
      `<a href="javascript:alert(1)">bad</a>`,
      `<img src="x" onerror="alert(1)">`,
      `<svg viewBox="0 0 10 10"><foreignObject><script>alert(2)</script></foreignObject><path d="M0 0"></path></svg>`,
    ].join("");
    const cleaned = sanitizeKatexHtml(dirty);
    expect(cleaned).toContain('<span class="katex" style="color:red">ok</span>');
    expect(cleaned).toContain('<svg viewBox="0 0 10 10"><path d="M0 0"></path></svg>');
    expect(cleaned).not.toMatch(/<script|<iframe|<a\b|<img|<foreignObject|onclick|onerror|javascript:|url\(/i);
  });
});
