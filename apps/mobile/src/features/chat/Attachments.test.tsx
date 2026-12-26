import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const captured = vi.hoisted(() => ({
  serverImages: [] as Record<string, unknown>[],
}));

vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ navigate: vi.fn() }) }));
vi.mock("@tanstack/react-query", () => ({ QueryClient: class {}, useQuery: () => ({ data: undefined }) }));
vi.mock("react-native", () => ({
  Pressable: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 1 },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
}));
vi.mock("@/features/files/fileOut", () => ({ readText: vi.fn(async () => "") }));
vi.mock("@/features/files/ServerImage", () => ({
  ServerImage: (props: Record<string, unknown>) => {
    captured.serverImages.push(props);
    return <img data-path={props.path as string} alt="" />;
  },
}));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      surfaceRaised: "#222222",
      textSecondary: "#666666",
      textTertiary: "#888888",
      border: "#333333",
      surface: "#111111",
      accent: "#FFB84D",
    },
    radius: { sm: 6, md: 10 },
    spacing: { xs: 4, sm: 8, md: 12 },
  }),
}));
vi.mock("@/ui", () => ({
  Icon: () => null,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

const { Attachments, computeAttachmentFrame } = await import("./Attachments");

describe("Attachments frame-0 sizing and ThumbHash wiring", () => {
  beforeEach(() => {
    captured.serverImages = [];
  });

  it("computes clamped landscape, portrait, fallback, and multi-image frames", () => {
    expect(computeAttachmentFrame({ width: 1600, height: 800, thumbhash: null }, true)).toEqual({ width: 240, height: 120 });
    expect(computeAttachmentFrame({ width: 800, height: 1600, thumbhash: null }, true)).toEqual({ width: 130, height: 260 });
    expect(computeAttachmentFrame({ width: 4000, height: 400, thumbhash: null }, true)).toEqual({ width: 240, height: 110 });
    expect(computeAttachmentFrame({ width: null, height: null, thumbhash: null }, true)).toEqual({ width: 220, height: 220 });
    expect(computeAttachmentFrame({ width: 1600, height: 800, thumbhash: null }, false)).toEqual({ width: 120, height: 120 });
  });

  it("forwards width, height, thumbhash, and computed frame size to ServerImage", () => {
    renderToStaticMarkup(
      <Attachments
        files={[
          {
            name: "sunset.webp",
            url: "/uploads/sunset.webp",
            kind: "image",
            width: 1200,
            height: 800,
            thumbhash: "ABC123",
          },
        ]}
      />,
    );
    expect(captured.serverImages).toHaveLength(1);
    expect(captured.serverImages[0]).toMatchObject({
      path: "/uploads/sunset.webp",
      thumbWidth: 480,
      width: 1200,
      height: 800,
      thumbhash: "ABC123",
      style: { width: 240, height: 160, borderRadius: 10 },
    });
  });

  it("uses canonical w=480 for all single photos and w=240 for multi-photo grids", () => {
    renderToStaticMarkup(
      <Attachments files={[{ name: "portrait.jpg", url: "/uploads/portrait.jpg", kind: "image", width: 800, height: 1600 }]} />,
    );
    expect(captured.serverImages[0]).toMatchObject({ path: "/uploads/portrait.jpg", thumbWidth: 480 });

    captured.serverImages = [];
    renderToStaticMarkup(<Attachments files={[{ name: "unknown.jpg", url: "/uploads/unknown.jpg", kind: "image" }]} />);
    expect(captured.serverImages[0]).toMatchObject({ path: "/uploads/unknown.jpg", thumbWidth: 480 });

    captured.serverImages = [];
    renderToStaticMarkup(
      <Attachments
        files={[
          { name: "one.jpg", url: "/uploads/one.jpg", kind: "image", width: 1200, height: 800 },
          { name: "two.jpg", url: "/uploads/two.jpg", kind: "image", width: 800, height: 1200 },
        ]}
      />,
    );
    expect(captured.serverImages.map((img) => img.thumbWidth)).toEqual([240, 240]);
  });
});
