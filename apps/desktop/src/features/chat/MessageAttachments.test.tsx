import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatFile } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { MessageAttachments } from "./MessageAttachments.tsx";

// Valid opaque landscape ThumbHash (approximate aspect ratio 7/4 = 1.75).
const LANDSCAPE_THUMBHASH = "IAgiJIiIiIiIiIiIiIiIiIiIiA==";

let originalCreateObjectURL: PropertyDescriptor | undefined;
let originalRevokeObjectURL: PropertyDescriptor | undefined;
let blobCounter = 0;

function renderAttachments(
  files: ChatFile[],
  options: {
    fetchBytes?: (url: string, signal?: AbortSignal) => Promise<ArrayBuffer>;
    onOpenFile?: (file: ChatFile) => void;
    withClient?: boolean;
  } = {},
) {
  const store = createWorkspaceStore({ demoMode: null });
  const fetchBytes = options.fetchBytes ?? vi.fn(() => new Promise<ArrayBuffer>(() => undefined));
  if (options.withClient !== false) {
    const mockClient = { fetchBytes } as unknown as OpenSecondApiClient;
    store.setState({ getClient: () => mockClient });
  } else {
    store.setState({ getClient: () => null });
  }
  const onOpenFile = options.onOpenFile ?? vi.fn();
  const rendered = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageAttachments files={files} mine={false} onOpenFile={onOpenFile} onOpenExternal={vi.fn()} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...rendered, store, fetchBytes, onOpenFile };
}

beforeEach(() => {
  blobCounter = 0;
  originalCreateObjectURL = Object.getOwnPropertyDescriptor(URL, "createObjectURL");
  originalRevokeObjectURL = Object.getOwnPropertyDescriptor(URL, "revokeObjectURL");
  Object.defineProperty(URL, "createObjectURL", {
    configurable: true,
    writable: true,
    value: vi.fn(() => {
      blobCounter += 1;
      return `blob:mock-${blobCounter}`;
    }),
  });
  Object.defineProperty(URL, "revokeObjectURL", {
    configurable: true,
    writable: true,
    value: vi.fn(),
  });
});

afterEach(() => {
  cleanup();
  if (originalCreateObjectURL) Object.defineProperty(URL, "createObjectURL", originalCreateObjectURL);
  else Reflect.deleteProperty(URL, "createObjectURL");
  if (originalRevokeObjectURL) Object.defineProperty(URL, "revokeObjectURL", originalRevokeObjectURL);
  else Reflect.deleteProperty(URL, "revokeObjectURL");
});

describe("MessageAttachments frame-0 image placeholders", () => {
  it("reserves exact aspect ratio immediately, shows lazy ThumbHash placeholder, and swaps cleanly into the real image", async () => {
    let resolveBytes!: (buf: ArrayBuffer) => void;
    const fetchBytes = vi.fn(
      () =>
        new Promise<ArrayBuffer>((resolve) => {
          resolveBytes = resolve;
        }),
    );
    const file: ChatFile = {
      name: "landscape.png",
      url: "/uploads/landscape.png",
      kind: "image",
      width: 1600,
      height: 900,
      thumbhash: LANDSCAPE_THUMBHASH,
    };

    renderAttachments([file], { fetchBytes });

    // Frame 0: reserves aspect-ratio box instead of showing a file chip.
    const frame = screen.getByTestId("chat-image-frame");
    expect(frame.style.width).toBe("300px");
    expect(frame.style.aspectRatio).toBe(String(1600 / 900));
    expect(screen.queryByText("landscape.png")).not.toBeInTheDocument();

    // Lazy ThumbHash module resolves into a blurred PNG data URI placeholder.
    const placeholder = await screen.findByTestId("chat-image-placeholder");
    expect(placeholder.getAttribute("src")).toMatch(/^data:image\/png;base64,/);
    expect(placeholder.style.filter).toBe("blur(10px)");

    // Real image bytes finish loading and replace the placeholder while keeping frame dimensions locked.
    resolveBytes(new Uint8Array([137, 80, 78, 71]).buffer);
    const realImg = await screen.findByAltText("landscape.png");
    expect(realImg.getAttribute("src")).toBe("blob:mock-1");
    expect(screen.queryByTestId("chat-image-placeholder")).not.toBeInTheDocument();
    expect(frame.style.width).toBe("300px");
    expect(frame.style.aspectRatio).toBe(String(1600 / 900));
  });

  it("uses decoded ThumbHash approximate aspect ratio when width and height are missing", async () => {
    let resolveBytes!: (buf: ArrayBuffer) => void;
    const fetchBytes = vi.fn(
      () =>
        new Promise<ArrayBuffer>((resolve) => {
          resolveBytes = resolve;
        }),
    );
    const file: ChatFile = {
      name: "ratio.png",
      url: "/uploads/ratio.png",
      kind: "image",
      thumbhash: LANDSCAPE_THUMBHASH,
    };

    renderAttachments([file], { fetchBytes });
    const frame = screen.getByTestId("chat-image-frame");
    expect(frame.style.width).toBe("300px");

    await screen.findByTestId("chat-image-placeholder");
    await waitFor(() => {
      expect(frame.style.aspectRatio).toBe("1.75");
    });

    resolveBytes(new Uint8Array([1, 2, 3]).buffer);
    await screen.findByAltText("ratio.png");
    expect(screen.queryByTestId("chat-image-placeholder")).not.toBeInTheDocument();
    expect(frame.style.aspectRatio).toBe("");
  });

  it("reserves exact portrait dimensions without loading ThumbHash when thumbhash is omitted", async () => {
    let resolveBytes!: (buf: ArrayBuffer) => void;
    const fetchBytes = vi.fn(
      () =>
        new Promise<ArrayBuffer>((resolve) => {
          resolveBytes = resolve;
        }),
    );
    const file: ChatFile = {
      name: "portrait.png",
      url: "/uploads/portrait.png",
      kind: "image",
      width: 400,
      height: 800,
    };

    renderAttachments([file], { fetchBytes });
    const frame = screen.getByTestId("chat-image-frame");
    expect(frame.style.width).toBe("120px");
    expect(frame.style.aspectRatio).toBe("0.5");
    expect(screen.queryByTestId("chat-image-placeholder")).not.toBeInTheDocument();

    resolveBytes(new Uint8Array([4, 5, 6]).buffer);
    const img = await screen.findByAltText("portrait.png");
    expect(img.getAttribute("src")).toBe("blob:mock-1");
    expect(frame.style.width).toBe("120px");
    expect(frame.style.aspectRatio).toBe("0.5");
  });

  it("falls back to FileAttachmentChip on fetch failure, image decode error, or preview:// URL", async () => {
    const onOpenFile = vi.fn();
    const fetchFailFile: ChatFile = {
      name: "broken-fetch.png",
      url: "/uploads/broken-fetch.png",
      kind: "image",
      width: 800,
      height: 600,
      thumbhash: LANDSCAPE_THUMBHASH,
    };
    const { unmount } = renderAttachments([fetchFailFile], {
      fetchBytes: vi.fn(() => Promise.reject(new Error("404"))),
      onOpenFile,
    });
    let fetchChip!: HTMLElement;
    await waitFor(() => {
      expect(screen.queryByTestId("chat-image-frame")).not.toBeInTheDocument();
      fetchChip = screen.getByRole("button", { name: "broken-fetch.png" });
    });
    fireEvent.click(fetchChip);
    expect(onOpenFile).toHaveBeenCalledWith(fetchFailFile);
    unmount();

    const decodeFailFile: ChatFile = {
      name: "broken-img.png",
      url: "data:image/png;base64,AA==",
      kind: "image",
    };
    const { unmount: unmountDecode } = renderAttachments([decodeFailFile], { onOpenFile });
    const img = await screen.findByAltText("broken-img.png");
    fireEvent.error(img);
    await waitFor(() => {
      expect(screen.queryByTestId("chat-image-frame")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "broken-img.png" })).toBeInTheDocument();
    });
    unmountDecode();

    const previewFetch = vi.fn(() => Promise.resolve(new ArrayBuffer(0)));
    renderAttachments([{ name: "demo.png", url: "preview://demo.png", kind: "image" }], { fetchBytes: previewFetch });
    expect(screen.queryByTestId("chat-image-frame")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "demo.png" })).toBeInTheDocument();
    expect(previewFetch).not.toHaveBeenCalled();
  });

  it("reads from desktop mediaCache before fetching and writes back on miss", async () => {
    const originalBridge = window.opensecond;
    const serverUrl = "https://hut.example.com";
    const get = vi.fn<NonNullable<OpenSecondBridge["mediaCache"]>["get"]>();
    const put = vi.fn<NonNullable<OpenSecondBridge["mediaCache"]>["put"]>().mockResolvedValue(true);
    window.opensecond = {
      ...getDesktopBridge(),
      mediaCache: {
        get,
        put,
        clearServer: vi.fn().mockResolvedValue(undefined),
        clearAll: vi.fn().mockResolvedValue(undefined),
      },
    };
    try {
      const cachedBytes = new Uint8Array([1, 2, 3, 4]);
      get.mockResolvedValueOnce({ bytes: cachedBytes, mimeType: "image/png" });
      const fetchOnHit = vi.fn(() => Promise.resolve(new ArrayBuffer(0)));
      const storeHit = createWorkspaceStore({ demoMode: null });
      storeHit.setState({ primaryUrl: serverUrl, getClient: () => ({ fetchBytes: fetchOnHit }) as unknown as OpenSecondApiClient });
      const hitView = render(
        <ThemeProvider>
          <ToastProvider>
            <WorkspaceStoreProvider value={storeHit}>
              <MessageAttachments
                files={[{ name: "hit.png", url: "/uploads/hit.png", kind: "image" }]}
                mine={false}
                onOpenFile={vi.fn()}
                onOpenExternal={vi.fn()}
              />
            </WorkspaceStoreProvider>
          </ToastProvider>
        </ThemeProvider>,
      );
      await screen.findByAltText("hit.png");
      expect(get).toHaveBeenCalledWith(serverUrl, "/uploads/hit.png");
      expect(fetchOnHit).not.toHaveBeenCalled();
      expect(put).not.toHaveBeenCalled();
      hitView.unmount();

      get.mockResolvedValueOnce(null);
      const fetchedBytes = new Uint8Array([9, 8, 7]).buffer;
      const fetchOnMiss = vi.fn(() => Promise.resolve(fetchedBytes));
      const storeMiss = createWorkspaceStore({ demoMode: null });
      storeMiss.setState({ primaryUrl: serverUrl, getClient: () => ({ fetchBytes: fetchOnMiss }) as unknown as OpenSecondApiClient });
      render(
        <ThemeProvider>
          <ToastProvider>
            <WorkspaceStoreProvider value={storeMiss}>
              <MessageAttachments
                files={[{ name: "miss.png", url: "/uploads/miss.png", kind: "image" }]}
                mine={false}
                onOpenFile={vi.fn()}
                onOpenExternal={vi.fn()}
              />
            </WorkspaceStoreProvider>
          </ToastProvider>
        </ThemeProvider>,
      );
      await screen.findByAltText("miss.png");
      expect(fetchOnMiss).toHaveBeenCalledWith("/uploads/miss.png", expect.any(AbortSignal));
      expect(put).toHaveBeenCalledWith(serverUrl, "/uploads/miss.png", new Uint8Array(fetchedBytes), "image/png");
    } finally {
      if (originalBridge) window.opensecond = originalBridge;
      else delete window.opensecond;
    }
  });
});
