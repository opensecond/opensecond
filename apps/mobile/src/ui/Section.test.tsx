import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(styles: T) => styles },
  View: ({ children, style }: { children?: ReactNode; style?: unknown }) => {
    const isDivider =
      typeof style === "object" && style !== null && !Array.isArray(style) && "height" in style && "backgroundColor" in style;
    return <div data-divider={isDivider ? "true" : undefined}>{children}</div>;
  },
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: { surface: "#fff", border: "#ccc" },
    radius: { lg: 12 },
    spacing: { xs: 4, sm: 8, lg: 16 },
    contrast: "normal",
    borderWidth: 1,
  }),
}));

vi.mock("./Chip", () => ({ Chip: ({ label }: { label: string }) => <span>{label}</span> }));
vi.mock("./SectionHeading", () => ({ SectionHeading: ({ children }: { children?: ReactNode }) => <h2>{children}</h2> }));
vi.mock("./Text", () => ({ Text: ({ children }: { children?: ReactNode }) => <span>{children}</span> }));

const { Section, SectionDivider, SectionDynamic } = await import("./Section");

const countDividers = (html: string): number => (html.match(/data-divider="true"/g) ?? []).length;

describe("Section hairlines", () => {
  it("renders hairlines between standard sibling rows", () => {
    const html = renderToStaticMarkup(
      <Section title="Rows">
        <span key="a">Row A</span>
        <span key="b">Row B</span>
        <span key="c">Row C</span>
      </Section>,
    );
    expect(countDividers(html)).toBe(2);
  });

  it("suppresses the automatic leading hairline for SectionDynamic so empty slots leave no trailing divider", () => {
    const html = renderToStaticMarkup(
      <Section title="This phone">
        <span key="push">Push</span>
        <span key="notifs">Notifications</span>
        <SectionDynamic key="health-slot">{null}</SectionDynamic>
      </Section>,
    );
    expect(countDividers(html)).toBe(1);
    expect(html).toContain("Push");
    expect(html).toContain("Notifications");
  });

  it("renders a divider inside SectionDynamic when the dynamic row supplies SectionDivider", () => {
    const html = renderToStaticMarkup(
      <Section title="This phone">
        <span key="push">Push</span>
        <span key="notifs">Notifications</span>
        <SectionDynamic key="health-slot">
          <>
            <SectionDivider />
            <span>Share Health</span>
          </>
        </SectionDynamic>
      </Section>,
    );
    expect(countDividers(html)).toBe(2);
    expect(html).toContain("Share Health");
  });
});
