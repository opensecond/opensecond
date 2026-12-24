import { cleanup, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ReportSplitPane } from "@/features/chat/ReportSplitPane.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge, HtmlPreviewRegistration } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { FileViewerHost } from "./FileViewerModal.tsx";
import { injectColorSchemeStyle } from "./fileViewerUtils.ts";

const originalBridge = typeof window !== "undefined" ? window.opensecond : undefined;

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  if (typeof window !== "undefined") {
    if (originalBridge) {
      window.opensecond = originalBridge;
    } else {
      delete window.opensecond;
    }
  }
});

function makeBridgeMock(filesOverrides: Partial<OpenSecondBridge["files"]> = {}): OpenSecondBridge {
  const base = getDesktopBridge();
  return {
    ...base,
    files: {
      ...base.files,
      ...filesOverrides,
    },
  };
}

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
  return {
    store,
    ...render(
      <ThemeProvider initialReducedMotion={true}>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("injectColorSchemeStyle", () => {
  it("preserves leading doctype and handles replacement tokens literally", () => {
    const doc = "<!doctype html><html><head><title>$& $$ $1</title></head><body><main>hi</main></body></html>";
    const injected = injectColorSchemeStyle(doc, "dark");
    expect(injected.startsWith("<!doctype html>")).toBe(true);
    expect(injected).toContain("<head><style>:root{color-scheme:dark;}</style><title>$& $$ $1</title></head>");

    const htmlOnly = "<html><body>hello</body></html>";
    expect(injectColorSchemeStyle(htmlOnly, "light")).toBe(
      "<html><head><style>:root{color-scheme:light;}</style></head><body>hello</body></html>",
    );

    const doctypeOnly = "<!DOCTYPE html><body>hello</body>";
    expect(injectColorSchemeStyle(doctypeOnly, "dark")).toBe("<!DOCTYPE html><style>:root{color-scheme:dark;}</style><body>hello</body>");

    const fragment = "<div>fragment</div>";
    expect(injectColorSchemeStyle(fragment, "light")).toBe("<style>:root{color-scheme:light;}</style><div>fragment</div>");
  });
});

describe("FileViewerHost and ReportSplitPane isolated HTML preview lifecycle", () => {
  it("registers, swaps, and releases isolated preview tokens via the Electron bridge without rendering srcdoc", async () => {
    let nextSeq = 0;
    const registerHtmlPreview = vi.fn((html: string): Promise<HtmlPreviewRegistration> => {
      nextSeq += 1;
      const token = nextSeq.toString(16).padStart(32, "0");
      void html;
      return Promise.resolve({
        token,
        url: `opensecond-preview://${token}/index.html`,
      });
    });
    const releaseHtmlPreview = vi.fn().mockResolvedValue(undefined);
    window.opensecond = makeBridgeMock({ registerHtmlPreview, releaseHtmlPreview });

    const store = createWorkspaceStore({ demoMode: null });
    const firstHtml = "<!doctype html><html><head></head><body><main id='stage'></main><script>1+1</script></body></html>";
    store.getState().openFileViewer(
      {
        name: "first-report.html",
        kind: "file",
        url: `data:text/html;charset=utf-8,${encodeURIComponent(firstHtml)}`,
      },
      "modal",
    );

    const { unmount } = renderWithProviders(
      <FileViewerHost>
        <div>workspace</div>
      </FileViewerHost>,
      store,
    );

    await waitFor(() => {
      const iframe = screen.getByTitle("first-report.html");
      expect(iframe.tagName).toBe("IFRAME");
      expect(iframe.closest(".fixed")).toHaveClass("eh-no-drag");
      expect(iframe.getAttribute("sandbox")).toBe("allow-scripts");
      expect(iframe.getAttribute("src")).toBe("opensecond-preview://00000000000000000000000000000001/index.html");
      expect(iframe.getAttribute("srcdoc")).toBeNull();
    });
    expect(registerHtmlPreview).toHaveBeenCalledTimes(1);
    expect(registerHtmlPreview.mock.calls[0]?.[0]).toContain("<script>1+1</script>");
    expect(releaseHtmlPreview).not.toHaveBeenCalled();

    // Switching to another HTML document registers a new token and releases the old one
    const secondHtml = "<!doctype html><html><body><h2>Second</h2></body></html>";
    store.getState().openFileViewer(
      {
        name: "second-report.html",
        kind: "file",
        url: `data:text/html;charset=utf-8,${encodeURIComponent(secondHtml)}`,
      },
      "modal",
    );

    await waitFor(() => {
      const iframe = screen.getByTitle("second-report.html");
      expect(iframe.getAttribute("src")).toBe("opensecond-preview://00000000000000000000000000000002/index.html");
      expect(iframe.getAttribute("srcdoc")).toBeNull();
    });
    expect(releaseHtmlPreview).toHaveBeenCalledWith("00000000000000000000000000000001");

    unmount();
    expect(releaseHtmlPreview).toHaveBeenCalledWith("00000000000000000000000000000002");
    store.getState().dispose();
  });

  it("does not flash srcdoc while registration is pending and releases tokens if unmounted in flight", async () => {
    let resolveReg!: (reg: HtmlPreviewRegistration) => void;
    const registerHtmlPreview = vi.fn(
      () =>
        new Promise<HtmlPreviewRegistration>((resolve) => {
          resolveReg = resolve;
        }),
    );
    const releaseHtmlPreview = vi.fn().mockResolvedValue(undefined);
    window.opensecond = makeBridgeMock({ registerHtmlPreview, releaseHtmlPreview });

    const store = createWorkspaceStore({ demoMode: null });
    store.getState().openFileViewer(
      {
        name: "pending.html",
        kind: "file",
        url: `data:text/html;charset=utf-8,${encodeURIComponent("<!doctype html><html><body>pending</body></html>")}`,
      },
      "modal",
    );

    const { unmount } = renderWithProviders(
      <FileViewerHost>
        <div>workspace</div>
      </FileViewerHost>,
      store,
    );

    expect(screen.getByTestId("viewer-html-stage")).toBeInTheDocument();
    expect(screen.queryByTitle("pending.html")).toBeNull();

    unmount();
    resolveReg({
      token: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      url: "opensecond-preview://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/index.html",
    });

    await waitFor(() => {
      expect(releaseHtmlPreview).toHaveBeenCalledWith("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    });
    store.getState().dispose();
  });

  it("falls back synchronously to srcDoc when running without Electron preview registration", () => {
    delete window.opensecond;
    const store = createWorkspaceStore({ demoMode: null });
    store.getState().openFileViewer(
      {
        name: "browser-fallback.html",
        kind: "file",
        url: `data:text/html;charset=utf-8,${encodeURIComponent("<!doctype html><html><body>fallback</body></html>")}`,
      },
      "modal",
    );

    renderWithProviders(
      <FileViewerHost>
        <div>workspace</div>
      </FileViewerHost>,
      store,
    );

    const iframe = screen.getByTitle("browser-fallback.html");
    expect(iframe.getAttribute("sandbox")).toBe("allow-scripts");
    expect(iframe.getAttribute("src")).toBeNull();
    expect(iframe.getAttribute("srcdoc")).toContain("fallback");
    store.getState().dispose();
  });

  it("also renders ReportSplitPane HTML via isolated preview tokens when Electron bridge is present", async () => {
    const registerHtmlPreview = vi.fn().mockResolvedValue({
      token: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      url: "opensecond-preview://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/index.html",
    });
    const releaseHtmlPreview = vi.fn().mockResolvedValue(undefined);
    window.opensecond = makeBridgeMock({ registerHtmlPreview, releaseHtmlPreview });

    const store = createWorkspaceStore({ demoMode: "report" });
    const { unmount } = renderWithProviders(
      <ReportSplitPane onOpenExternal={vi.fn()}>
        <div>chat-body</div>
      </ReportSplitPane>,
      store,
    );

    await waitFor(() => {
      const iframe = screen.getByTitle("Electron + Rust Runtime Profile");
      expect(iframe.getAttribute("sandbox")).toBe("allow-scripts");
      expect(iframe.getAttribute("src")).toBe("opensecond-preview://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/index.html");
      expect(iframe.getAttribute("srcdoc")).toBeNull();
    });

    unmount();
    expect(releaseHtmlPreview).toHaveBeenCalledWith("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    store.getState().dispose();
  });
});
