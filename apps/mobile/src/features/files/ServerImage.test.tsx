import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const captured = vi.hoisted(() => ({
  views: [] as Record<string, unknown>[],
  images: [] as Record<string, unknown>[],
  spinners: 0,
  icons: [] as string[],
}));

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 } },
  View: ({ children, style, ...rest }: { children?: ReactNode; style?: unknown } & Record<string, unknown>) => {
    captured.views.push({ style, ...rest });
    return <div>{children}</div>;
  },
  Image: (props: Record<string, unknown>) => {
    captured.images.push(props);
    return <img data-testid={props.testID as string | undefined} src={(props.source as { uri?: string } | undefined)?.uri} alt="" />;
  },
  ActivityIndicator: () => {
    captured.spinners += 1;
    return <i data-spinner="true" />;
  },
}));
vi.mock("@/api", () => ({ isServerPath: (p: string) => p.startsWith("/") }));
vi.mock("@/services", () => ({
  api: { files: { source: (p: string) => ({ uri: `https://example.com${p}` }) } },
  serverImageLoader: undefined,
}));
vi.mock("@/theme", () => ({ useTheme: () => ({ colors: { surfaceRaised: "#222222", textTertiary: "#888888" } }) }));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => {
    captured.icons.push(name);
    return <i data-icon={name} />;
  },
}));

const { ServerImage } = await import("./ServerImage");

// Valid opaque 1x1 ThumbHash bytes encoded in base64 (constant mid-grey, landscape 7:4)
const SAMPLE_THUMBHASH = Buffer.from([
  0x20, 0x08, 0x20, 0x04, 0x80, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88,
  0x88, 0x88, 0x88, 0x88, 0x88,
]).toString("base64");

describe("ServerImage frame-0 placeholders and aspect ratio", () => {
  beforeEach(() => {
    captured.views = [];
    captured.images = [];
    captured.spinners = 0;
    captured.icons = [];
  });

  it("reserves exact aspectRatio from width/height and renders blurred ThumbHash placeholder instead of spinner", () => {
    const html = renderToStaticMarkup(
      <ServerImage path="/uploads/photo.webp" thumbWidth={480} width={1600} height={900} thumbhash={SAMPLE_THUMBHASH} />,
    );
    expect(html).toContain('data-testid="server-image-placeholder"');
    expect(captured.spinners).toBe(0);
    expect(captured.images).toHaveLength(2);
    expect(captured.images[0]).toMatchObject({ testID: "server-image-placeholder", blurRadius: 2 });
    const frameStyles = captured.views[0]!.style as (Record<string, unknown> | undefined)[];
    expect(frameStyles).toContainEqual({ aspectRatio: 1600 / 900 });
  });

  it("falls back to ThumbHash header aspectRatio when width and height are omitted", () => {
    renderToStaticMarkup(<ServerImage path="/uploads/photo.webp" thumbhash={SAMPLE_THUMBHASH} />);
    const frameStyles = captured.views[0]!.style as (Record<string, unknown> | undefined)[];
    expect(frameStyles.some((s) => s && typeof s.aspectRatio === "number" && Math.abs(s.aspectRatio - 7 / 4) < 0.01)).toBe(true);
  });

  it("shows ActivityIndicator when no ThumbHash is available", () => {
    const html = renderToStaticMarkup(<ServerImage path="/uploads/plain.png" />);
    expect(html).not.toContain("server-image-placeholder");
    expect(captured.images).toHaveLength(1);
    expect(captured.spinners).toBe(1);
  });
});
