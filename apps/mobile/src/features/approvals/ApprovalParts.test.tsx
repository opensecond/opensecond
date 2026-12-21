import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID }: Props) {
    const Tag = tag;
    return <Tag data-testid={testID}>{children}</Tag>;
  }
  return Box;
}

vi.mock("react-native", () => ({ StyleSheet: { create: <T,>(s: T) => s }, View: box("div") }));
vi.mock("@/theme", () => ({
  monoFont: "monospace",
  useTheme: () => ({ colors: { background: "#F8F6F2", borderDefault: "#E7E1D7" }, spacing: { xs: 4 } }),
}));
vi.mock("@/ui", () => ({ Card: box("div"), Chip: ({ label }: { label: string }) => <i>{label}</i>, Text: box("span") }));

const { PaymentFacts } = await import("./ApprovalParts");

describe("a payment's facts", () => {
  it("tables the amount, then the agent's monthly limit when it has one", () => {
    const html = renderToStaticMarkup(<PaymentFacts amountCents={24_800} currency="USD" limitCents={50_000} />);
    expect(html).toContain('data-testid="payment-facts"');
    expect(html).toMatch(/Amount.*248\.00 USD.*Monthly limit.*500\.00 USD \/ month/);
  });

  it("leaves the limit out when the agent has none", () => {
    const html = renderToStaticMarkup(<PaymentFacts amountCents={24_800} currency="USD" limitCents={null} />);
    expect(html).toContain("248.00 USD");
    expect(html).not.toContain("Monthly limit");
  });
});
