import { createRequire } from "node:module";
import { isValidElement, type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { TaskArtifact } from "@/api";
import { MediaGalleryView, MediaViewer, RoundSwitcher, getMediaViewerItemType } from "./MediaGallery";
import { groupResultRounds } from "./resultRounds";
import { mediaKind, splitOutputs } from "./threadState";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string };

vi.mock("@shopify/flash-list", () => ({
  FlashList: ({ data, renderItem }: { data: TaskArtifact[]; renderItem: (i: { item: TaskArtifact; index: number }) => ReactNode }) => (
    <div data-testid="flashlist">
      {data.map((item, index) => (
        <div key={item.id}>{renderItem({ item, index })}</div>
      ))}
    </div>
  ),
}));

vi.mock("react-native", () => ({
  StyleSheet: { create: <T extends Record<string, unknown>>(styles: T) => styles, absoluteFill: {} },
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  ScrollView: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, accessibilityLabel }: Props) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </button>
  ),
  Modal: ({ children }: Props) => <dialog open>{children}</dialog>,
  useWindowDimensions: () => ({ width: 390, height: 844 }),
}));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 0, bottom: 0, left: 0, right: 0 }) }));
vi.mock("@/features/files/FileScreen", () => ({ Video: ({ path }: { path: string }) => <video data-video={path} /> }));
vi.mock("@/features/files/ServerImage", () => ({
  ServerImage: ({ path }: { path: string }) => <img data-server-image={path} alt="" />,
}));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: { focal: "#6E6CF0" },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { sm: 8, md: 12, lg: 16 },
  }),
}));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  LeftEdgeSwipeBack: ({ children, enabled }: { children?: ReactNode; enabled?: boolean; onBack?: () => void }) => (
    <div data-edge-swipe={String(enabled !== false)}>{children}</div>
  ),
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));

const html = (node: ReactNode) => renderToStaticMarkup(node).replace(/<!-- -->/g, "");

const items: TaskArtifact[] = [
  { id: 1, kind: "image", name: "avatar.png", caption: "Avatar", thumb: "/api/artifacts/1/thumb", url: "/api/artifacts/1", at: "" },
  {
    id: 2,
    kind: "video/mp4",
    name: "walkthrough.mp4",
    caption: "Walkthrough",
    thumb: "/api/artifacts/2/thumb",
    url: "/api/artifacts/2",
    at: "",
  },
  { id: 3, kind: "file", name: "banner.webp", url: "/api/artifacts/3", at: "" },
];

/** Every element in a rendered tree (function components called through), to reach a Pressable's handler. */
function elements(node: ReactNode): ReactElement<Record<string, unknown>>[] {
  if (Array.isArray(node)) return node.flatMap(elements);
  if (!isValidElement<Record<string, unknown>>(node)) return [];
  const own = [node, ...elements(node.props.children as ReactNode)];
  return typeof node.type === "function" && (node.type === MediaViewer || node.type === RoundSwitcher || node.type.name === "Still")
    ? [...own, ...elements((node.type as (p: unknown) => ReactNode)(node.props))]
    : own;
}

const find = (root: ReactNode, key: string, value: string) => elements(root).find((e) => e.props[key] === value);

describe("a task's media gallery", () => {
  const view = (index: number, open: boolean, handlers = { onIndex: vi.fn(), onOpen: vi.fn(), onClose: vi.fn() }) => ({
    node: MediaGalleryView({ items, index, open, ...handlers }),
    ...handlers,
  });

  it("finds pictures and videos, apart from the HTML report, the other files and the logs", () => {
    expect(mediaKind({ kind: "file", name: "demo.MOV" })).toBe("video");
    expect(mediaKind({ kind: "image/gif", name: "a" })).toBe("image");
    expect(mediaKind({ kind: "pdf", name: "brief.pdf" })).toBeNull();
    const split = splitOutputs([
      ...items,
      { id: 4, kind: "html", name: "report.html", url: "/a/4", at: "" },
      { id: 5, kind: "pdf", name: "brief.pdf", url: "/a/5", at: "" },
      { id: 6, kind: "md", name: "task-9.md", caption: "Browser log", url: "/a/6", at: "" },
    ]);
    expect(split.media.map((a) => a.id)).toEqual([1, 2, 3]);
    expect(split.outputs.map((a) => a.id)).toEqual([4, 5]);
    expect(split.logs.map((a) => a.id)).toEqual([6]);
  });

  it("features one item, counts them, and marks videos with a play badge in the filmstrip", () => {
    const out = html(view(0, false).node);
    expect(out).toContain('data-testid="thread-media-gallery"');
    expect(out).toContain("2 images · 1 video");
    expect(out).toContain("1 / 3");
    expect(out).toContain('data-testid="thread-media-filmstrip"');
    expect(out).toContain('data-testid="thread-media-thumb-2"');
    expect(out).toContain('data-testid="thread-media-play"');
    expect(out).toContain('aria-label="Open Avatar fullscreen"');
    // A video featured invites to play it.
    expect(html(view(1, false).node)).toContain('aria-label="Play Walkthrough fullscreen"');
  });

  it("switches the featured item from the filmstrip and opens the fullscreen viewer from the stage", () => {
    const v = view(0, false);
    (find(v.node, "testID", "thread-media-thumb-2")!.props.onPress as () => void)();
    expect(v.onIndex).toHaveBeenCalledWith(1);
    (find(v.node, "testID", "thread-media-stage")!.props.onPress as () => void)();
    expect(v.onOpen).toHaveBeenCalled();
  });

  it("plays the video in view fullscreen, swipes between items and closes", () => {
    const v = view(1, true);
    const out = html(v.node);
    expect(out).toContain('data-testid="thread-media-viewer"');
    expect(out).toContain('data-video="/api/artifacts/2"');
    expect(out).toContain("2 / 3");
    const viewer = elements(v.node).find((e) => e.type === MediaViewer)!;
    const tree = MediaViewer(viewer.props as Parameters<typeof MediaViewer>[0]);
    const swipeBack = elements(tree).find((e) => typeof e.props.onBack === "function")!;
    expect(swipeBack.props.enabled).toBe(true);
    expect(swipeBack.props.scrim).toBe(true);
    (swipeBack.props.onBack as () => void)();
    expect(v.onClose).toHaveBeenCalledTimes(1);
    v.onClose.mockClear();
    const list = elements(tree).find((e) => typeof e.props.onMomentumScrollEnd === "function")!;
    expect(list.props).toMatchObject({
      horizontal: true,
      pagingEnabled: true,
      initialScrollIndex: 1,
      maintainVisibleContentPosition: { disabled: true },
      getItemType: getMediaViewerItemType,
      extraData: { index: 1, width: 390, height: 844, top: 0 },
    });
    expect(getMediaViewerItemType(items[0]!)).toBe("image");
    expect(getMediaViewerItemType(items[1]!)).toBe("video");
    (list.props.onMomentumScrollEnd as (e: unknown) => void)({ nativeEvent: { contentOffset: { x: 780 } } });
    expect(v.onIndex).toHaveBeenCalledWith(2);
    (find(tree, "accessibilityLabel", "Close")!.props.onPress as () => void)();
    expect(v.onClose).toHaveBeenCalledTimes(1);
  });
});

describe("a task's media in rounds", () => {
  const shot = (id: number, name: string, round: number, position: number, caption: string | null = null): TaskArtifact => ({
    id,
    kind: "image",
    name,
    caption,
    url: `/api/artifacts/${id}`,
    at: "",
    round,
    position,
  });
  const rounds = groupResultRounds([
    shot(22, "02-grouped-working-light.png", 2, 1),
    shot(21, "01-grouped-working-dark.png", 2, 0),
    shot(11, "01-rows-dark.png", 1, 0),
  ]);
  const latest = rounds[1]!.frames.map((f) => f.art);
  const view = (round: number, choosing = false, onRound = vi.fn(), onChoosing = vi.fn()) =>
    MediaGalleryView({
      items: rounds[round - 1]!.frames.map((f) => f.art),
      index: 0,
      open: false,
      onIndex: vi.fn(),
      onOpen: vi.fn(),
      onClose: vi.fn(),
      rounds,
      round,
      choosing,
      onChoosing,
      onRound,
    });

  it("shows the latest round 01 → N with readable titles and the raw file name small", () => {
    expect(latest.map((a) => a.id)).toEqual([21, 22]);
    const out = html(view(2));
    expect(out).toContain("Round 2 (Latest)");
    expect(out).toContain('data-testid="thread-media-title">Grouped working · Dark<');
    expect(out).toContain('data-testid="thread-media-file">01-grouped-working-dark.png<');
    expect(out).not.toContain("Viewing superseded");
    expect(out).not.toContain('data-testid="thread-media-round-list"');
  });

  it("lists the rounds, older ones superseded, and picks one", () => {
    const onRound = vi.fn();
    const node = view(2, true, onRound);
    const out = html(node);
    expect(out).toContain("Latest · 2 images");
    expect(out).toContain("Superseded · 1 image");
    (find(node, "testID", "thread-media-round-1")!.props.onPress as () => void)();
    expect(onRound).toHaveBeenCalledWith(1);
  });

  it("says when an older round is shown, with the way back to the latest", () => {
    const onRound = vi.fn();
    const node = view(1, false, onRound);
    expect(html(node)).toContain("Viewing superseded Round 1");
    (find(node, "testID", "thread-media-back-to-latest")!.props.onPress as () => void)();
    expect(onRound).toHaveBeenCalledWith(2);
  });

  it("hides the switcher with a single round", () => {
    const one = groupResultRounds([shot(1, "a.png", 1, 0)]);
    const out = html(
      MediaGalleryView({
        items: one[0]!.frames.map((f) => f.art),
        index: 0,
        open: false,
        onIndex: vi.fn(),
        onOpen: vi.fn(),
        onClose: vi.fn(),
        rounds: one,
        round: 1,
      }),
    );
    expect(out).not.toContain('data-testid="thread-media-rounds"');
    expect(out).not.toContain("Round 1");
  });
});
