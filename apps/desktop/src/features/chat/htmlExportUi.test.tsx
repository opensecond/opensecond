import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { FileViewerHost } from "@/features/fileViewer/FileViewerModal.tsx";
import { PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge, ExportHtmlToPdfRequest, ExportHtmlToPdfResult, SaveFileRequest, SaveFileResult } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ReportSplitPane } from "./ReportSplitPane.tsx";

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

function renderWithStore(ui: ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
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

describe("ReportSplitPane & FileViewerHost HTML Export Menu", () => {
  it("keeps the narrow-window report sheet clear of the header's drag region, with a working backdrop", () => {
    const width = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(900);
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly notify: () => void) {}
        observe() {
          this.notify();
        }
        disconnect() {}
      },
    );
    const store = createWorkspaceStore({ demoMode: "report" });
    renderWithStore(
      <ReportSplitPane onOpenExternal={vi.fn()}>
        <div>chat-body</div>
      </ReportSplitPane>,
      store,
    );
    const sheet = screen.getByTestId("report-sheet");
    expect(sheet).toHaveClass("eh-no-drag", "fixed");
    fireEvent.click(sheet.querySelector('[aria-hidden="true"]')!);
    expect(screen.queryByTestId("report-sheet")).not.toBeInTheDocument();
    width.mockRestore();
    vi.unstubAllGlobals();
    store.getState().dispose();
  });

  it("disables Export while report is loading or errored", async () => {
    const store = createWorkspaceStore({ demoMode: "report" });
    renderWithStore(
      <ReportSplitPane onOpenExternal={vi.fn()}>
        <div>chat-body</div>
      </ReportSplitPane>,
      store,
    );

    const trigger = screen.getByTestId("html-export-trigger");
    expect(trigger).toBeEnabled();

    store.setState((s) => (s.reportPane ? { reportPane: { ...s.reportPane, loading: true } } : s));
    await waitFor(() => expect(screen.getByTestId("html-export-trigger")).toBeDisabled());

    store.setState((s) => (s.reportPane ? { reportPane: { ...s.reportPane, loading: false, error: "Network error", html: null } } : s));
    await waitFor(() => expect(screen.getByTestId("html-export-trigger")).toBeDisabled());
    store.getState().dispose();
  });

  it("exports PDF with loading spinner, success toast, reveal action, and handles failures", async () => {
    let resolvePdf!: (value: ExportHtmlToPdfResult) => void;
    const exportHtmlToPdf = vi
      .fn<(request: ExportHtmlToPdfRequest) => Promise<ExportHtmlToPdfResult>>()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolvePdf = resolve;
          }),
      )
      .mockResolvedValueOnce({ saved: false, error: "Disk full" })
      .mockResolvedValueOnce({ saved: false, canceled: true });
    const revealPath = vi.fn().mockResolvedValue(true);

    window.opensecond = makeBridgeMock({ exportHtmlToPdf, revealPath });

    const store = createWorkspaceStore({ demoMode: "report" });
    renderWithStore(
      <ReportSplitPane onOpenExternal={vi.fn()}>
        <div>chat-body</div>
      </ReportSplitPane>,
      store,
    );

    fireEvent.click(screen.getByTestId("html-export-trigger"));
    expect(screen.getByRole("menuitem", { name: "Export as PDF (.pdf)" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Export as HTML (.html)" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Export as Markdown (.md)" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("menuitem", { name: "Export as PDF (.pdf)" }));

    await waitFor(() => {
      expect(screen.getByTestId("html-export-trigger")).toBeDisabled();
      expect(screen.getByTestId("html-export-trigger")).toHaveAttribute("aria-busy", "true");
    });

    await waitFor(() => expect(exportHtmlToPdf).toHaveBeenCalledTimes(1));
    const firstPdfReq = exportHtmlToPdf.mock.calls[0]?.[0];
    expect(firstPdfReq?.defaultName).toBe("Electron + Rust Runtime Profile.pdf");
    expect(firstPdfReq?.html).toContain("Electron + Rust Runtime Profile");

    resolvePdf({ saved: true, path: "/tmp/Electron + Rust Runtime Profile.pdf" });

    await waitFor(() => {
      expect(screen.getByText("Exported Electron + Rust Runtime Profile.pdf")).toBeInTheDocument();
    });
    expect(screen.getByTestId("html-export-trigger")).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: "Show in folder" }));
    expect(revealPath).toHaveBeenCalledWith("/tmp/Electron + Rust Runtime Profile.pdf");

    // Second trigger: failure toast
    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as PDF (.pdf)" }));
    await waitFor(() => {
      expect(screen.getByText("PDF export failed")).toBeInTheDocument();
      expect(screen.getByText("Disk full")).toBeInTheDocument();
    });

    // Third trigger: canceled dialog produces no new error toast
    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as PDF (.pdf)" }));
    await waitFor(() => expect(exportHtmlToPdf).toHaveBeenCalledTimes(3));
    expect(screen.queryByText("Canceled")).not.toBeInTheDocument();

    store.getState().dispose();
  });

  it("exports raw HTML and converted Markdown (.md) via saveFile with success toasts", async () => {
    const saveFile = vi
      .fn<(request: SaveFileRequest) => Promise<SaveFileResult>>()
      .mockResolvedValueOnce({ saved: true, path: "/tmp/report.html" })
      .mockResolvedValueOnce({ saved: true, path: "/tmp/report.md" });

    window.opensecond = makeBridgeMock({ saveFile });

    const store = createWorkspaceStore({ demoMode: "report" });
    renderWithStore(
      <ReportSplitPane onOpenExternal={vi.fn()}>
        <div>chat-body</div>
      </ReportSplitPane>,
      store,
    );

    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as HTML (.html)" }));

    await waitFor(() => {
      expect(screen.getByText("Exported Electron + Rust Runtime Profile.html")).toBeInTheDocument();
    });

    const htmlReq = saveFile.mock.calls[0]?.[0];
    expect(htmlReq).toMatchObject({
      name: "Electron + Rust Runtime Profile.html",
      mimeType: "text/html",
      mode: "dialog",
      filters: [{ name: "HTML Document", extensions: ["html", "htm"] }],
    });
    expect(htmlReq?.text).toContain("<!doctype html>");

    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as Markdown (.md)" }));

    await waitFor(() => {
      expect(screen.getByText("Exported Electron + Rust Runtime Profile.md")).toBeInTheDocument();
    });

    const mdCall = saveFile.mock.calls[1]?.[0];
    expect(mdCall).toMatchObject({
      name: "Electron + Rust Runtime Profile.md",
      mimeType: "text/markdown",
      mode: "dialog",
      filters: [{ name: "Markdown Document", extensions: ["md"] }],
    });
    expect(mdCall?.text).toContain("# Electron + Rust Runtime Profile");
    expect(mdCall?.text).toContain("| Surface | Mechanism | Status |");
    store.getState().dispose();
  });

  it("shows Export menu on HTML files in FileViewerHost and keeps Save for non-HTML files", async () => {
    const exportHtmlToPdf = vi
      .fn<(request: ExportHtmlToPdfRequest) => Promise<ExportHtmlToPdfResult>>()
      .mockResolvedValue({ saved: true, path: "/tmp/runtime-profile.pdf" });
    const saveFile = vi
      .fn<(request: SaveFileRequest) => Promise<SaveFileResult>>()
      .mockResolvedValue({ saved: true, path: "/tmp/runtime-profile.md" });
    window.opensecond = makeBridgeMock({ exportHtmlToPdf, saveFile });

    const store = createWorkspaceStore({ demoMode: "preview" });
    const htmlFile = PREVIEW_SAMPLE_FILES.find((f) => f.name.endsWith(".html"))!;
    store.getState().openFileViewer(htmlFile, "modal");

    renderWithStore(
      <FileViewerHost>
        <div>workspace</div>
      </FileViewerHost>,
      store,
    );

    expect(screen.getByTestId("viewer-html-stage")).toBeInTheDocument();
    expect(screen.getByTestId("html-export-trigger")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as PDF (.pdf)" }));

    await waitFor(() => expect(exportHtmlToPdf).toHaveBeenCalledTimes(1));
    const viewerPdfReq = exportHtmlToPdf.mock.calls[0]?.[0];
    expect(viewerPdfReq?.defaultName).toBe("runtime-profile.pdf");
    expect(viewerPdfReq?.html).toContain("Electron + Rust Runtime Profile");

    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as Markdown (.md)" }));

    await waitFor(() => expect(saveFile).toHaveBeenCalledTimes(1));
    const viewerMdReq = saveFile.mock.calls[0]?.[0];
    expect(viewerMdReq).toMatchObject({
      name: "runtime-profile.md",
      mimeType: "text/markdown",
      mode: "dialog",
      filters: [{ name: "Markdown Document", extensions: ["md"] }],
    });
    expect(viewerMdReq?.text).toContain("# Electron + Rust Runtime Profile");

    // Switching to an image file hides Export menu and restores plain Save button
    fireEvent.click(screen.getByText("architecture-overview.svg"));
    expect(screen.queryByTestId("html-export-trigger")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" })).toBeInTheDocument();

    store.getState().dispose();
  });

  it("supports data:text/html URLs in FileViewerHost and shows danger toast if export rejects", async () => {
    const saveFile = vi.fn().mockRejectedValueOnce(new Error("Permission denied"));
    window.opensecond = makeBridgeMock({ saveFile });

    const store = createWorkspaceStore({ demoMode: null });
    const inlineHtml = "<!doctype html><html><body><h1>Inline Summary</h1><p>Works offline.</p></body></html>";
    store.getState().openFileViewer(
      {
        name: "inline-summary.html",
        kind: "file",
        url: `data:text/html;charset=utf-8,${encodeURIComponent(inlineHtml)}`,
      },
      "split",
    );

    renderWithStore(
      <FileViewerHost>
        <div>workspace</div>
      </FileViewerHost>,
      store,
    );

    expect(screen.getByTestId("viewer-html-stage")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("html-export-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Export as Markdown (.md)" }));

    await waitFor(() => {
      expect(saveFile).toHaveBeenCalledWith({
        name: "inline-summary.md",
        text: "# Inline Summary\n\nWorks offline.",
        mimeType: "text/markdown",
        mode: "dialog",
        filters: [{ name: "Markdown Document", extensions: ["md"] }],
      });
      expect(screen.getByText("Could not export Markdown")).toBeInTheDocument();
      expect(screen.getByText("Permission denied")).toBeInTheDocument();
    });

    store.getState().dispose();
  });
});
