import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;

const seen = vi.hoisted(() => ({ props: new Map<string, Record<string, unknown>>() }));

vi.mock("react-native", () => {
  function Box({ children, testID, accessibilityLabel, style, ...rest }: Props) {
    if (testID) seen.props.set(testID, rest);
    const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    return (
      <div data-testid={testID} aria-label={accessibilityLabel} data-style={flat ? JSON.stringify(flat) : undefined}>
        {children}
      </div>
    );
  }
  return {
    StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
    View: Box,
    Pressable: Box,
    Alert: { alert: vi.fn() },
  };
});
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: {
      text: "#F5F2EC",
      surfaceL1: "#141414",
      surfaceL2: "#191919",
      borderLight: "#1F1F1F",
      borderDefault: "#2A2A2A",
      borderHeavy: "#3C3C3C",
      controlFill: "#191919",
      controlActive: "#292929",
      controlEdge: "#353535",
      shadow: "#000000",
      focal: "#F5F2EC",
      statusSuccess: "#7FD3A3",
      statusWarning: "#E4B558",
      statusWarningBg: "#2C2111",
      statusWarningText: "#F4C87B",
      textTertiary: "#94908A",
      textSecondary: "#B0ACA6",
    },
    spacing: { sm: 8, md: 12, lg: 16 },
    radius: { lg: 16 },
  }),
}));
vi.mock("@/ui", () => ({
  Button: () => null,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

const { HandoffBanner } = await import("./Banners");

const noop = () => undefined;
beforeEach(() => seen.props.clear());

describe("the browser handoff in the chat", () => {
  const line = "OpenSecond handed you the browser: Sign in";

  it("has its own × to dismiss it, a full touch target, apart from the tap that opens the browser", () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    const html = renderToStaticMarkup(<HandoffBanner line={line} onOpen={onOpen} onDismiss={onDismiss} />);
    expect(html).toContain('aria-label="Dismiss: gives the browser back"');
    expect(html).toContain('data-icon="close"');
    expect(html).toMatch(/data-testid="handoff-dismiss"[^>]*&quot;width&quot;:44,&quot;height&quot;:44/);
    (seen.props.get("handoff-dismiss")!.onPress as () => void)();
    expect(onDismiss).toHaveBeenCalledOnce();
    expect(onOpen).not.toHaveBeenCalled();
    (seen.props.get("handoff-open")!.onPress as () => void)();
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it("takes no second tap while it is being dismissed", () => {
    renderToStaticMarkup(<HandoffBanner line={line} onOpen={noop} onDismiss={noop} dismissing />);
    expect(seen.props.get("handoff-dismiss")!.disabled).toBe(true);
  });
});
