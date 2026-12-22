import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { ChatFile } from "@/api/types.ts";
import { Badge, Button, IconButton, Markdown, SplitPane, cn, useTheme, useToast, Icon } from "@/design-system/index.ts";
import { HtmlExportMenu } from "@/features/chat/HtmlExportMenu.tsx";
import { PREVIEW_FILE_TEXT_CONTENT, PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";
import { PREVIEW_REPORT_HTML } from "@/state/previewFixtures.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { classifyFileKind, runsAsProgram } from "./fileSafety.ts";
import { decodeHeicBytesToBlobUrl, isHeicFile } from "./heicClient.ts";
import {
  bytesToBase64DataUrl,
  clampZoom,
  inferFileMimeType,
  injectColorSchemeStyle,
  tokenizeCodeLine,
  truncateForViewer,
  type SyntaxTokenKind,
} from "./fileViewerUtils.ts";
import { SandboxedHtmlFrame } from "./SandboxedHtmlFrame.tsx";

const SYNTAX_CLASSES: Record<SyntaxTokenKind, string> = {
  plain: "text-[var(--eh-text)]",
  keyword: "font-semibold text-[var(--eh-text)]",
  string: "text-[var(--eh-success-text)]",
  comment: "italic text-[var(--eh-text-faint)]",
  number: "text-[var(--eh-warn-text)]",
  type: "text-[var(--eh-info-text)]",
};

function decodeDataTextUrl(url: string): string | null {
  if (!url.startsWith("data:")) return null;
  const comma = url.indexOf(",");
  if (comma < 0) return null;
  const meta = url.slice(0, comma).toLowerCase();
  const payload = url.slice(comma + 1);
  try {
    if (meta.includes(";base64")) {
      const bin = atob(payload);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
      return new TextDecoder("utf-8").decode(bytes);
    }
    return decodeURIComponent(payload);
  } catch {
    return null;
  }
}

function buildSamplePdfDataUrl(): string {
  const minimalPdf = `%PDF-1.1
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 420 260] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length 64 >> stream
BT /F1 14 Tf 36 180 Td (OpenSecond Embedded PDF Preview) Tj ET
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj
xref
0 6
0000000000 65535 f 
0000000009 00000 n 
0000000058 00000 n 
0000000115 00000 n 
0000000241 00000 n 
0000000355 00000 n 
trailer << /Size 6 /Root 1 0 R >>
startxref
425
%%EOF`;
  return `data:application/pdf;charset=utf-8,${encodeURIComponent(minimalPdf)}`;
}

/** Modal + Split-Pane native File Viewer panel supporting images (zoom/pan), PDFs, HTML reports, Markdown, syntax-highlighted code, and OS actions. */
export function FileViewerPanel() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const { scheme } = useTheme();
  const fileViewer = useWorkspace((s) => s.fileViewer);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [draggingPan, setDraggingPan] = useState<{ startX: number; startY: number; origX: number; origY: number } | null>(null);
  const [textContent, setTextContent] = useState<string | null>(null);
  const [blobUrl, setBlobUrl] = useState<string | null>(null);
  const [binaryPayload, setBinaryPayload] = useState<{ bytes: ArrayBuffer; mimeType: string } | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [rawMarkdown, setRawMarkdown] = useState(false);
  const [copied, setCopied] = useState(false);

  const file = fileViewer?.file ?? null;
  const kind = file ? classifyFileKind(file.name, file.url, file.kind) : null;
  const isProgram = file ? runsAsProgram(file.name, file.path) : false;

  useEffect(() => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
    setRawMarkdown(false);
    setTextContent(null);
    setBlobUrl(null);
    setBinaryPayload(null);
    setLoadError(null);
    if (!file || !kind) return undefined;

    if (connectionMode === "preview") {
      if (kind === "html" && file.url.startsWith("preview://")) {
        setTextContent(PREVIEW_REPORT_HTML);
        return undefined;
      }
      if (file.url.startsWith("preview://file/")) {
        if (kind === "pdf") {
          setBlobUrl(buildSamplePdfDataUrl());
        } else {
          setTextContent(PREVIEW_FILE_TEXT_CONTENT[file.url] ?? `// Preview content for ${file.name}\n`);
        }
        return undefined;
      }
    }

    if (file.url.startsWith("data:") || file.url.startsWith("blob:")) {
      const dataMime = file.url.startsWith("data:") ? file.url.slice(5).split(";")[0]?.toLowerCase() : undefined;
      if (kind === "image" && isHeicFile(file.name, dataMime) && file.url.startsWith("data:")) {
        const comma = file.url.indexOf(",");
        const base64Part = comma > 0 && file.url.slice(0, comma).includes(";base64") ? file.url.slice(comma + 1) : "";
        if (base64Part) {
          let cancelled = false;
          setLoading(true);
          const rawStr = atob(base64Part);
          const bytes = new Uint8Array(rawStr.length);
          for (let i = 0; i < rawStr.length; i += 1) bytes[i] = rawStr.charCodeAt(i);
          setBinaryPayload({ bytes: bytes.buffer, mimeType: dataMime || "image/heic" });
          decodeHeicBytesToBlobUrl(file.url, bytes)
            .then((decoded) => {
              if (cancelled) return;
              if (decoded.ok) {
                setBlobUrl(decoded.url);
                setLoadError(null);
              } else {
                setLoadError(decoded.reason);
              }
            })
            .catch(() => {
              if (!cancelled) setLoadError("Could not decode HEIC image.");
            })
            .finally(() => {
              if (!cancelled) setLoading(false);
            });
          return () => {
            cancelled = true;
          };
        }
      }
      setBlobUrl(file.url);
      return undefined;
    }

    const client = store.getState().getClient();
    if (!client) {
      if (connectionMode === "preview") {
        if (kind === "code" || kind === "markdown") {
          setTextContent(`# ${file.name}\n\nPreview content loaded for ${file.url}.`);
        } else if (kind === "pdf") {
          setBlobUrl(buildSamplePdfDataUrl());
        } else {
          setBlobUrl(file.url);
        }
      } else {
        setLoadError("Connect to a server to load this file.");
      }
      return undefined;
    }

    const controller = new AbortController();
    setLoading(true);
    if (kind === "code" || kind === "markdown" || kind === "html") {
      client
        .fetchText(file.url, controller.signal)
        .then((txt) => {
          setTextContent(txt);
          setLoadError(null);
        })
        .catch((err) => {
          setTextContent(null);
          setLoadError(err instanceof Error ? err.message : "Could not load file contents.");
        })
        .finally(() => setLoading(false));
    } else if (kind === "pdf" || kind === "image" || kind === "video" || file.url) {
      client
        .fetchBytes(file.url, controller.signal)
        .then(async (buf) => {
          if (controller.signal.aborted) return;
          const mime = inferFileMimeType(file.name || file.url);
          setBinaryPayload({ bytes: buf, mimeType: mime });
          if (kind === "image" && isHeicFile(file.name || file.url, mime)) {
            const decoded = await decodeHeicBytesToBlobUrl(file.url, buf);
            if (controller.signal.aborted) return;
            if (decoded.ok) {
              setBlobUrl(decoded.url);
              setLoadError(null);
            } else {
              setLoadError(decoded.reason);
            }
            return;
          }
          if (kind === "pdf" || kind === "image" || kind === "video") {
            const url = URL.createObjectURL(new Blob([buf], { type: mime }));
            setBlobUrl(url);
          }
          setLoadError(null);
        })
        .catch((err) => {
          setBinaryPayload(null);
          setLoadError(err instanceof Error ? err.message : "Could not load attachment.");
        })
        .finally(() => setLoading(false));
    } else {
      setLoading(false);
    }

    return () => {
      controller.abort();
    };
  }, [file, kind, connectionMode, store]);

  useEffect(() => {
    const isHeic = Boolean(file && isHeicFile(file.name || file.url));
    return () => {
      if (!isHeic && blobUrl && blobUrl.startsWith("blob:")) URL.revokeObjectURL(blobUrl);
    };
  }, [blobUrl, file]);

  const handleSave = async (mode: "downloads" | "dialog") => {
    if (!file) return;
    const mimeType = binaryPayload?.mimeType ?? inferFileMimeType(file.name || file.url);
    let dataUrl: string | undefined;
    if (blobUrl?.startsWith("data:")) {
      dataUrl = blobUrl;
    } else if (binaryPayload) {
      dataUrl = bytesToBase64DataUrl(binaryPayload.bytes, binaryPayload.mimeType);
    } else if (blobUrl?.startsWith("blob:")) {
      const resp = await fetch(blobUrl);
      const buf = await resp.arrayBuffer();
      dataUrl = bytesToBase64DataUrl(buf, mimeType);
    } else if (textContent === null && file.url && !file.url.startsWith("preview://")) {
      const client = store.getState().getClient();
      if (client) {
        const buf = await client.fetchBytes(file.url);
        dataUrl = bytesToBase64DataUrl(buf, mimeType);
      }
    }

    const res = await getDesktopBridge().files.saveFile({
      name: file.name,
      dataUrl,
      text: dataUrl ? undefined : (textContent ?? ""),
      mimeType: dataUrl ? mimeType : kind === "html" ? "text/html" : "text/plain",
      mode,
    });
    if (res.saved) {
      pushToast({ title: `Saved ${file.name}`, description: res.path ?? undefined, tone: "success" });
    }
  };

  // Keyboard shortcuts when FileViewer is open: Cmd/Ctrl+=, -, 0, S
  useEffect(() => {
    if (!file) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;
      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        setZoom((z) => clampZoom(z * 1.25));
      } else if (e.key === "-") {
        e.preventDefault();
        setZoom((z) => clampZoom(z * 0.8));
      } else if (e.key === "0") {
        e.preventDefault();
        setZoom(1);
        setPan({ x: 0, y: 0 });
      } else if (e.key.toLowerCase() === "s") {
        e.preventDefault();
        handleSave("downloads").catch(() => undefined);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- binds while viewer file is active
  }, [file, blobUrl, textContent]);

  const truncatedText = useMemo(() => (textContent !== null ? truncateForViewer(textContent) : null), [textContent]);

  if (!fileViewer || !file || !kind) {
    return null;
  }

  const showZoomControls = kind === "image" || kind === "pdf" || kind === "code" || kind === "markdown";

  const resolvedHtml =
    kind === "html"
      ? (textContent ??
        (file.url.startsWith("data:text/html") ? decodeDataTextUrl(file.url) : null) ??
        (connectionMode === "preview" ? PREVIEW_REPORT_HTML : null))
      : null;

  const copyContents = () => {
    const val = resolvedHtml ?? textContent ?? file.url;
    navigator.clipboard?.writeText(val).catch(() => undefined);
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const renderPreviewSwitchBar = () => {
    if (connectionMode !== "preview") return null;
    return (
      <div className="flex flex-wrap items-center gap-1.5 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-1.5 text-micro">
        <span className="text-[var(--eh-text-faint)]">Preview samples:</span>
        {PREVIEW_SAMPLE_FILES.map((sample: ChatFile) => (
          <button
            key={sample.name}
            type="button"
            onClick={() => store.getState().openFileViewer(sample, fileViewer.mode)}
            className={cn(
              "rounded px-1.5 py-0.5 transition-colors",
              sample.name === file.name
                ? "bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)]"
                : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)]",
            )}
          >
            {sample.name}
          </button>
        ))}
      </div>
    );
  };

  const renderBody = () => {
    if (loading) {
      return <div className="flex flex-1 items-center justify-center p-8 text-list text-[var(--eh-text-muted)]">Loading file…</div>;
    }

    if (isProgram && kind !== "code") {
      return (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
          <Icon name="shield-alert" className="h-9 w-9 text-[var(--eh-warn)]" />
          <div className="text-body font-semibold text-[var(--eh-text)]">Executable file protected</div>
          <p className="max-w-[420px] text-list text-[var(--eh-text-muted)]">
            This file runs as a program and is never launched directly. You can save it or reveal it safely in your file manager.
          </p>
        </div>
      );
    }

    if (kind === "image") {
      const src = blobUrl ?? file.url;
      return (
        <div
          data-testid="viewer-image-stage"
          onDoubleClick={() => {
            setZoom((z) => (z > 1.2 ? 1 : 2.5));
            setPan({ x: 0, y: 0 });
          }}
          onPointerDown={(e) => {
            if (zoom <= 1) return;
            setDraggingPan({ startX: e.clientX, startY: e.clientY, origX: pan.x, origY: pan.y });
          }}
          onPointerMove={(e) => {
            if (!draggingPan) return;
            setPan({ x: draggingPan.origX + (e.clientX - draggingPan.startX), y: draggingPan.origY + (e.clientY - draggingPan.startY) });
          }}
          onPointerUp={() => setDraggingPan(null)}
          className={cn(
            "flex flex-1 items-center justify-center overflow-hidden bg-[var(--eh-bg)] p-4 select-none",
            zoom > 1 ? "cursor-grab active:cursor-grabbing" : "cursor-zoom-in",
          )}
        >
          <img
            src={src}
            alt={file.name}
            draggable={false}
            style={{
              transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
              transition: draggingPan ? "none" : "transform 150ms ease-out",
            }}
            className="max-h-full max-w-full rounded-[8px] object-contain shadow-[var(--eh-shadow-md)]"
          />
        </div>
      );
    }

    if (kind === "pdf") {
      const pdfSrc = blobUrl ?? file.url;
      return (
        <div data-testid="viewer-pdf-stage" className="flex flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
          <iframe
            title={file.name}
            src={pdfSrc}
            style={{ transform: zoom !== 1 ? `scale(${zoom})` : undefined, transformOrigin: "top center" }}
            className="h-full w-full flex-1 border-0 bg-[var(--eh-bg)]"
          />
        </div>
      );
    }

    if (kind === "html") {
      if (!resolvedHtml) {
        return (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-list text-[var(--eh-text-muted)]">
            {loadError ?? "HTML report could not be loaded."}
          </div>
        );
      }
      const styled = injectColorSchemeStyle(resolvedHtml, scheme);
      return (
        <div data-testid="viewer-html-stage" className="flex flex-1 overflow-hidden bg-[var(--eh-bg)]">
          <SandboxedHtmlFrame title={file.name} html={styled} className="h-full w-full border-0" />
        </div>
      );
    }

    if (loadError) {
      return (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-list text-[var(--eh-danger)]">
          {loadError}
        </div>
      );
    }

    if (kind === "markdown" && truncatedText && !rawMarkdown) {
      return (
        <div data-testid="viewer-markdown-stage" className="flex-1 overflow-y-auto bg-[var(--eh-bg)] p-6">
          <div style={{ fontSize: `${Math.round(14 * zoom)}px` }} className="mx-auto max-w-[740px]">
            <Markdown source={truncatedText.text} />
            {truncatedText.truncated && (
              <p className="mt-4 text-caption text-[var(--eh-text-faint)]">
                The rest of this file exceeds 1 MiB. Save it locally to inspect the full file.
              </p>
            )}
          </div>
        </div>
      );
    }

    if ((kind === "code" || kind === "markdown") && truncatedText) {
      const lines = truncatedText.text.split("\n");
      return (
        <div data-testid="viewer-code-stage" className="flex-1 overflow-auto bg-[var(--eh-inset-bg)] p-4 font-mono">
          <div style={{ fontSize: `${Math.round(12.5 * zoom)}px` }} className="min-w-max leading-[1.6]">
            {lines.map((line, idx) => (
              <div key={idx} className="flex gap-4 px-2 hover:bg-[var(--eh-hover)]">
                <span className="w-9 shrink-0 select-none text-right tabular-nums text-[var(--eh-text-faint)]">{idx + 1}</span>
                <span className="whitespace-pre">
                  {tokenizeCodeLine(line).map((tok, tIdx) => (
                    <span key={tIdx} className={SYNTAX_CLASSES[tok.kind]}>
                      {tok.text}
                    </span>
                  ))}
                </span>
              </div>
            ))}
          </div>
        </div>
      );
    }

    if (kind === "video") {
      return (
        <div className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] p-4">
          <video controls playsInline src={blobUrl ?? file.url} className="max-h-full max-w-full rounded-[10px]" />
        </div>
      );
    }

    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
        <Icon name="file-text" className="h-9 w-9 text-[var(--eh-text-muted)]" />
        <div className="text-body font-semibold text-[var(--eh-text)]">{file.name}</div>
        <p className="max-w-[400px] text-list text-[var(--eh-text-muted)]">
          This document previews natively when saved to Downloads or opened in its default OS application.
        </p>
      </div>
    );
  };

  const panel = (
    <div
      data-testid="file-viewer-panel"
      role={fileViewer.mode === "modal" ? "dialog" : undefined}
      aria-label={`File viewer: ${file.name}`}
      className={cn(
        "flex flex-col overflow-hidden text-[var(--eh-text)]",
        fileViewer.mode === "modal"
          ? "h-[85vh] w-[min(92vw,1120px)] rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-bg)] shadow-[var(--eh-shadow-lg)]"
          : "h-full w-full border-l border-[var(--eh-border)] bg-[var(--eh-bg)]",
      )}
    >
      {/* Header Toolbar */}
      <div className="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-4">
        <div className="flex min-w-0 items-center gap-2">
          <Icon name="file-text" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" />
          <span className="truncate text-list font-semibold">{file.name}</span>
          <Badge tone="neutral">{kind}</Badge>
          {isProgram && <Badge tone="warn">Program guard</Badge>}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {kind === "markdown" && (
            <Button
              size="sm"
              variant="ghost"
              iconLeft={<Icon name="code" className="h-3.5 w-3.5" />}
              onClick={() => setRawMarkdown((v) => !v)}
            >
              {rawMarkdown ? "Rendered" : "Source"}
            </Button>
          )}

          {showZoomControls && (
            <>
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Zoom out"
                tooltip="Zoom out (⌘-)"
                icon={<Icon name="zoom-out" className="h-3.5 w-3.5" />}
                onClick={() => setZoom((z) => clampZoom(z * 0.8))}
              />
              <Button
                size="sm"
                variant="ghost"
                aria-label="Reset zoom"
                onClick={() => {
                  setZoom(1);
                  setPan({ x: 0, y: 0 });
                }}
              >
                {Math.round(zoom * 100)}%
              </Button>
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Zoom in"
                tooltip="Zoom in (⌘+)"
                icon={<Icon name="zoom-in" className="h-3.5 w-3.5" />}
                onClick={() => setZoom((z) => clampZoom(z * 1.25))}
              />
            </>
          )}

          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Copy file content"
            tooltip="Copy"
            icon={
              copied ? <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" /> : <Icon name="copy" className="h-3.5 w-3.5" />
            }
            onClick={copyContents}
          />
          {kind === "html" ? (
            <HtmlExportMenu
              html={resolvedHtml}
              title={file.name}
              disabled={loading || Boolean(loadError) || !resolvedHtml}
              variant="secondary"
            />
          ) : (
            <Button
              size="sm"
              variant="secondary"
              iconLeft={<Icon name="download" className="h-3.5 w-3.5" />}
              onClick={() => {
                handleSave("downloads").catch(() => undefined);
              }}
            >
              Save
            </Button>
          )}
          {file.path && (
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Reveal in folder"
              tooltip="Reveal in folder"
              icon={<Icon name="folder-open" className="h-3.5 w-3.5" />}
              onClick={() => {
                getDesktopBridge()
                  .files.revealPath(file.path!)
                  .catch(() => undefined);
              }}
            />
          )}
          {/^https?:\/\//i.test(file.url) && !isProgram && (
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Open externally"
              tooltip="Open in default app"
              icon={<Icon name="external-link" className="h-3.5 w-3.5" />}
              onClick={() => {
                getDesktopBridge()
                  .shell.openExternal(file.url)
                  .catch(() => undefined);
              }}
            />
          )}
          <IconButton
            size="sm"
            variant="ghost"
            aria-label={fileViewer.mode === "modal" ? "Dock to split pane" : "Pop out to modal"}
            tooltip={fileViewer.mode === "modal" ? "Split pane" : "Modal view"}
            icon={
              fileViewer.mode === "modal" ? (
                <Icon name="columns" className="h-3.5 w-3.5" />
              ) : (
                <Icon name="maximize" className="h-3.5 w-3.5" />
              )
            }
            onClick={() => store.getState().setFileViewerMode(fileViewer.mode === "modal" ? "split" : "modal")}
          />
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Close file viewer"
            tooltip="Close (Esc)"
            icon={<Icon name="x" className="h-4 w-4" />}
            onClick={() => store.getState().closeFileViewer()}
          />
        </div>
      </div>

      {renderPreviewSwitchBar()}
      {renderBody()}
    </div>
  );

  return panel;
}

/** Modal + Split-Pane native File Viewer host (kept synchronous for unit tests and direct callers). */
export function FileViewerHost({ children }: { children: ReactNode }) {
  const fileViewer = useWorkspace((s) => s.fileViewer);
  const [splitWidth, setSplitWidth] = useState(500);

  if (fileViewer?.mode === "split") {
    return (
      <SplitPane
        side="right"
        widthPx={splitWidth}
        onWidthChange={setSplitWidth}
        minPx={360}
        maxPx={820}
        defaultPx={500}
        minOtherPx={360}
        paneLabel="Resize file viewer pane"
        pane={<FileViewerPanel />}
        className="min-w-0 flex-1"
      >
        {children}
      </SplitPane>
    );
  }

  return (
    <>
      {children}
      {fileViewer ? (
        <div className="eh-no-drag fixed inset-0 z-50 flex items-center justify-center bg-[var(--eh-overlay)] p-4 backdrop-blur-[2px]">
          <FileViewerPanel />
        </div>
      ) : null}
    </>
  );
}
