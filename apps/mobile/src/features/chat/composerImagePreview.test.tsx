import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Composer, UploadStrip } from "./Composer";
import { ComposerImageLightbox } from "./ComposerImageLightbox";
import type { Upload } from "./uploads";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface CapturedElement {
  type: string;
  props: Record<string, unknown>;
}

const mocks = vi.hoisted(() => {
  const captured: CapturedElement[] = [];
  const state = {
    uploads: [] as Upload[],
    remove: vi.fn<(id: string) => void>(),
    hookSlots: [] as unknown[],
    hookCursor: 0,
    setStateCalls: 0,
  };
  return { captured, state };
});

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: (initial: unknown) => {
      const idx = mocks.state.hookCursor++;
      if (!(idx in mocks.state.hookSlots)) {
        mocks.state.hookSlots[idx] = typeof initial === "function" ? (initial as () => unknown)() : initial;
      }
      const setState = (next: unknown) => {
        mocks.state.setStateCalls += 1;
        mocks.state.hookSlots[idx] = typeof next === "function" ? (next as (prev: unknown) => unknown)(mocks.state.hookSlots[idx]) : next;
      };
      return [mocks.state.hookSlots[idx], setState];
    },
  };
});

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 44, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("react-native", () => {
  const makeHost = (tag: string) => {
    const Host = (props: Record<string, unknown> & { children?: ReactNode }) => {
      mocks.captured.push({ type: tag, props });
      const { children, testID, accessibilityLabel } = props;
      if (tag === "Pressable") {
        return React.createElement(
          "button",
          {
            type: "button",
            "data-testid": testID,
            "aria-label": accessibilityLabel,
          },
          children,
        );
      }
      if (tag === "Modal") {
        return React.createElement("dialog", { open: true, "data-testid": testID }, children);
      }
      if (tag === "Image") {
        return React.createElement("img", {
          alt: (accessibilityLabel as string | undefined) ?? "",
          src: (props.source as { uri?: string } | undefined)?.uri,
        });
      }
      if (tag === "TextInput") {
        return React.createElement("textarea", { defaultValue: props.value as string | undefined });
      }
      return React.createElement("div", { "data-testid": testID, "aria-label": accessibilityLabel }, children);
    };
    Host.displayName = `Mock${tag}`;
    return Host;
  };

  return {
    Platform: { OS: "ios" },
    ActivityIndicator: makeHost("ActivityIndicator"),
    Image: makeHost("Image"),
    Linking: { openSettings: vi.fn() },
    Modal: makeHost("Modal"),
    Pressable: makeHost("Pressable"),
    ScrollView: makeHost("ScrollView"),
    StyleSheet: {
      hairlineWidth: 1,
      absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
      create: <T extends Record<string, unknown>>(styles: T) => styles,
    },
    TextInput: makeHost("TextInput"),
    View: makeHost("View"),
    Text: makeHost("Text"),
  };
});

vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children }: { children?: ReactNode }) => React.createElement("div", null, children) },
  View: ({ children }: { children?: ReactNode }) => React.createElement("div", null, children),
  FadeIn: { duration: () => undefined },
  FadeOut: { duration: () => undefined },
  LinearTransition: { duration: () => undefined },
  useReducedMotion: () => false,
}));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { fast: 140, base: 180 },
  useTheme: () => ({
    scheme: "dark" as const,
    chatStyle: "open" as const,
    warm: false,
    colors: {
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#23262E",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#818CF8",
      accentSoft: "#1E1B4B",
      primary: "#818CF8",
      onPrimary: "#FFFFFF",
      bubbleMine: "#23262E",
      onBubbleMine: "#F2F3F5",
      bubbleTheirs: "#181A1F",
      track: "#181A1F",
      raised: "#23262E",
      raisedEdge: "#343844",
      outline: "#343844",
      danger: "#F87171",
      warning: "#FBBF24",
      done: "#34D399",
      needsYou: "#FBBF24",
      onStatus: "#FFFFFF",
    },
    radius: { xs: 4, sm: 8, md: 12, lg: 16, pill: 999 },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    type: {
      body: { fontSize: 16 },
      headline: { fontSize: 17 },
      callout: { fontSize: 15 },
      footnote: { fontSize: 13 },
      caption: { fontSize: 12 },
    },
  }),
}));

vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  AgentMentionChip: () => null,
  GlassPill: ({ children }: { children?: ReactNode }) => React.createElement("div", null, children),
  Icon: ({ name }: { name: string }) => React.createElement("span", { "data-icon": name }),
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) =>
    React.createElement("span", { "data-testid": testID }, children),
  castRoleFor: () => "guide",
}));

vi.mock("@/features/files/ZoomableImage", () => ({
  VIEWER_BACKDROP: "#0B0D10",
  ZoomableImage: (props: Record<string, unknown>) => {
    mocks.captured.push({ type: "ZoomableImage", props });
    return React.createElement("div", {
      "data-testid": "zoomable-image",
      "data-local-uri": props.localUri as string | undefined,
      "data-path": props.path as string | undefined,
      "aria-label": props.accessibilityLabel as string | undefined,
    });
  },
}));

vi.mock("./useDictation", () => ({
  useDictation: () => ({ listening: false, preparing: false, error: null, clearError: vi.fn(), toggle: vi.fn(), discard: vi.fn() }),
}));

vi.mock("./useUploads", () => ({
  useUploads: () => ({
    uploads: mocks.state.uploads,
    files: mocks.state.uploads.flatMap((u) => (u.status === "sent" && u.file ? [u.file] : [])),
    sending: mocks.state.uploads.some((u) => u.status === "sending" || u.status === "compressing"),
    error: null,
    clearError: vi.fn(),
    canScan: false,
    takePhoto: vi.fn(),
    recordVideo: vi.fn(),
    scanDocument: vi.fn(),
    pickMedia: vi.fn(),
    pickFile: vi.fn(),
    remove: mocks.state.remove,
  }),
}));

vi.mock("./VoiceBar", () => ({ VoiceBar: () => null, ListeningPill: () => null }));
vi.mock("./QuoteView", () => ({ QuoteView: () => null }));
vi.mock("./MentionList", () => ({ MentionList: () => null }));

const img1: Upload = {
  id: "u1",
  name: "photo-one.jpg",
  kind: "image",
  uri: "file:///tmp/photo-one.jpg",
  status: "sent",
  file: { name: "photo-one.jpg", kind: "image", url: "/uploads/photo-one.jpg" },
};

const img2: Upload = {
  id: "u2",
  name: "photo-two.png",
  kind: "image",
  uri: "file:///tmp/photo-two.png",
  status: "sending",
  progress: 0.45,
};

const imgFailed: Upload = {
  id: "u3",
  name: "broken.png",
  kind: "image",
  uri: "file:///tmp/broken.png",
  status: "failed",
  error: "Too large",
};

const docFile: Upload = {
  id: "u4",
  name: "notes.pdf",
  kind: "file",
  uri: "file:///tmp/notes.pdf",
  status: "sent",
  file: { name: "notes.pdf", kind: "file", url: "/uploads/notes.pdf" },
};

const findByTestId = (testID: string) => mocks.captured.find((e) => e.props.testID === testID);
const findAll = (type: string) => mocks.captured.filter((e) => e.type === type);

function renderComposerCycle(): string {
  mocks.captured.length = 0;
  mocks.state.hookCursor = 0;
  return renderToStaticMarkup(
    React.createElement(Composer, {
      text: "",
      setText: vi.fn(),
      placeholder: "Message",
      onSend: vi.fn(),
    }),
  );
}

beforeEach(() => {
  mocks.captured.length = 0;
  mocks.state.uploads = [];
  mocks.state.remove = vi.fn((id: string) => {
    mocks.state.uploads = mocks.state.uploads.filter((u) => u.id !== id);
  });
  mocks.state.hookSlots = [];
  mocks.state.hookCursor = 0;
  mocks.state.setStateCalls = 0;
});

describe("UploadStrip", () => {
  it("makes image thumbnails tappable preview buttons while preserving sibling remove X buttons and skipping non-images", () => {
    const onRemove = vi.fn();
    const onPreviewImage = vi.fn();

    renderToStaticMarkup(
      React.createElement(UploadStrip, {
        uploads: [img1, img2, imgFailed, docFile],
        onRemove,
        onPreviewImage,
      }),
    );

    const scroll = findAll("ScrollView")[0]!;
    expect(scroll.props.keyboardShouldPersistTaps).toBe("handled");

    const preview1 = findByTestId("composer-upload-preview-u1")!;
    expect(preview1.props.accessibilityRole).toBe("imagebutton");
    expect(preview1.props.accessibilityLabel).toBe("Preview photo-one.jpg");
    expect(preview1.props.accessibilityHint).toBe("Opens full-screen image preview");
    (preview1.props.onPress as () => void)();
    expect(onPreviewImage).toHaveBeenCalledWith("u1");
    expect(onRemove).not.toHaveBeenCalled();

    const remove1 = findByTestId("composer-upload-remove-u1")!;
    expect(remove1.props.accessibilityRole).toBe("button");
    expect(remove1.props.accessibilityLabel).toBe("Remove photo-one.jpg");
    (remove1.props.onPress as () => void)();
    expect(onRemove).toHaveBeenCalledWith("u1");
    expect(onPreviewImage).toHaveBeenCalledTimes(1);

    // Uploading and failed images remain tappable; status veil ignores pointer events.
    const preview2 = findByTestId("composer-upload-preview-u2")!;
    expect(preview2.props.accessibilityLabel).toBe("Preview photo-two.png, sending 45%");
    const preview3 = findByTestId("composer-upload-preview-u3")!;
    expect(preview3.props.accessibilityLabel).toBe("Preview broken.png, Too large");
    const veils = findAll("View").filter((e) => e.props.pointerEvents === "none");
    expect(veils.length).toBeGreaterThanOrEqual(2);

    // Non-image file does not render a preview trigger, only remove.
    expect(findByTestId("composer-upload-preview-u4")).toBeUndefined();
    expect(findByTestId("composer-upload-remove-u4")).toBeDefined();
  });
});

describe("ComposerImageLightbox", () => {
  it("renders nothing when activeId is null or missing from images", () => {
    const empty1 = renderToStaticMarkup(
      React.createElement(ComposerImageLightbox, {
        images: [img1],
        activeId: null,
        onSelect: vi.fn(),
        onClose: vi.fn(),
        onRemove: vi.fn(),
      }),
    );
    expect(empty1).toBe("");

    const empty2 = renderToStaticMarkup(
      React.createElement(ComposerImageLightbox, {
        images: [img1],
        activeId: "missing",
        onSelect: vi.fn(),
        onClose: vi.fn(),
        onRemove: vi.fn(),
      }),
    );
    expect(empty2).toBe("");
  });

  it("renders full-screen Modal with ZoomableImage localUri, close, multi-image strip, status subtitle, and Remove attachment", () => {
    const onSelect = vi.fn();
    const onClose = vi.fn();
    const onRemove = vi.fn();

    const html = renderToStaticMarkup(
      React.createElement(ComposerImageLightbox, {
        images: [img1, img2, imgFailed],
        activeId: "u2",
        onSelect,
        onClose,
        onRemove,
      }),
    );

    const modal = findAll("Modal")[0]!;
    expect(modal.props.presentationStyle).toBe("fullScreen");
    expect(modal.props.statusBarTranslucent).toBe(true);
    expect(modal.props.navigationBarTranslucent).toBe(true);
    (modal.props.onRequestClose as () => void)();
    expect(onClose).toHaveBeenCalledTimes(1);

    const zoomable = findAll("ZoomableImage")[0]!;
    expect(zoomable.props.localUri).toBe("file:///tmp/photo-two.png");
    expect(zoomable.props.accessibilityLabel).toBe("photo-two.png");

    expect(html).toContain("photo-two.png");
    expect(html).toContain("2 / 3 · Uploading 45%");
    expect(findByTestId("composer-lightbox-strip")).toBeDefined();

    const thumb3 = findByTestId("composer-lightbox-thumb-u3")!;
    expect(thumb3.props.accessibilityLabel).toBe("Show broken.png, 3 of 3");
    (thumb3.props.onPress as () => void)();
    expect(onSelect).toHaveBeenCalledWith("u3");

    const closeBtn = findByTestId("composer-lightbox-close")!;
    expect(closeBtn.props.accessibilityLabel).toBe("Close preview");
    (closeBtn.props.onPress as () => void)();
    expect(onClose).toHaveBeenCalledTimes(2);

    const removeBtn = findByTestId("composer-lightbox-remove")!;
    expect(removeBtn.props.accessibilityLabel).toBe("Remove attachment photo-two.png");
    (removeBtn.props.onPress as () => void)();
    expect(onRemove).toHaveBeenCalledWith("u2");
  });

  it("shows failed status text without a thumbnail strip for a single image draft", () => {
    const html = renderToStaticMarkup(
      React.createElement(ComposerImageLightbox, {
        images: [imgFailed],
        activeId: "u3",
        onSelect: vi.fn(),
        onClose: vi.fn(),
        onRemove: vi.fn(),
      }),
    );

    expect(html).toContain("Too large");
    expect(findByTestId("composer-lightbox-strip")).toBeUndefined();
  });
});

describe("Composer image preview integration", () => {
  it("opens preview on thumbnail tap, switches images, closes cleanly, reopens, and removes the attachment", () => {
    mocks.state.uploads = [img1, img2, docFile];

    // Initial closed state
    renderComposerCycle();
    expect(findByTestId("composer-image-lightbox")).toBeUndefined();

    // Direct strip remove works without opening preview
    (findByTestId("composer-upload-remove-u4")!.props.onPress as () => void)();
    expect(mocks.state.remove).toHaveBeenCalledWith("u4");
    expect(mocks.state.uploads.map((u) => u.id)).toEqual(["u1", "u2"]);

    // Tap first image thumbnail -> lightbox opens on u1
    renderComposerCycle();
    (findByTestId("composer-upload-preview-u1")!.props.onPress as () => void)();
    renderComposerCycle();
    expect(findByTestId("composer-image-lightbox")).toBeDefined();
    expect(findAll("ZoomableImage")[0]!.props.localUri).toBe("file:///tmp/photo-one.jpg");

    // Switch to u2 via filmstrip thumbnail
    (findByTestId("composer-lightbox-thumb-u2")!.props.onPress as () => void)();
    renderComposerCycle();
    expect(findAll("ZoomableImage")[0]!.props.localUri).toBe("file:///tmp/photo-two.png");

    // Close preview -> both images remain attached
    (findByTestId("composer-lightbox-close")!.props.onPress as () => void)();
    renderComposerCycle();
    expect(findByTestId("composer-image-lightbox")).toBeUndefined();
    expect(mocks.state.uploads.map((u) => u.id)).toEqual(["u1", "u2"]);

    // Reopen on u1 -> Remove attachment removes u1 and closes preview while keeping u2
    (findByTestId("composer-upload-preview-u1")!.props.onPress as () => void)();
    renderComposerCycle();
    expect(findByTestId("composer-image-lightbox")).toBeDefined();
    (findByTestId("composer-lightbox-remove")!.props.onPress as () => void)();
    expect(mocks.state.remove).toHaveBeenCalledWith("u1");

    renderComposerCycle();
    expect(findByTestId("composer-image-lightbox")).toBeUndefined();
    expect(mocks.state.uploads.map((u) => u.id)).toEqual(["u2"]);
    expect(findByTestId("composer-upload-preview-u2")).toBeDefined();
  });
});
