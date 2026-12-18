import { useEffect, useState, type ReactNode } from "react";
import { IconButton, Skeleton, SplitPane, useTheme, type ColorScheme, Icon } from "@/design-system/index.ts";
import { SandboxedHtmlFrame } from "@/features/fileViewer/SandboxedHtmlFrame.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { HtmlExportMenu } from "./HtmlExportMenu.tsx";

function applySchemeToHtmlDoc(rawHtml: string, scheme: ColorScheme): string {
  const withAttr = /<html\b([^>]*)>/i.test(rawHtml)
    ? rawHtml.replace(/<html\b([^>]*)>/i, (_match, attrs: string) => `<html${attrs} data-eh-scheme="${scheme}">`)
    : `<!doctype html><html data-eh-scheme="${scheme}"><head><meta name="color-scheme" content="${scheme}"></head><body>${rawHtml}</body></html>`;
  const schemeStyle = `<style>:root{color-scheme:${scheme};}</style>`;
  if (/<head\b[^>]*>/i.test(withAttr)) {
    return withAttr.replace(/<head\b([^>]*)>/i, (m) => `${m}${schemeStyle}`);
  }
  return `${schemeStyle}${withAttr}`;
}

/** The canvas split: chat 40% (at least 33%) beside the canvas 60% (at least 32%); the ratio is remembered. */
export const CANVAS_SHARE_DEFAULT = 0.6;
export const CANVAS_SHARE_MIN = 0.32;
export const CANVAS_SHARE_MAX = 0.67;
/** Below this width the canvas leaves the split for a right sheet (90% wide, at most 448px). */
export const CANVAS_SHEET_BELOW_PX = 1100;
const CANVAS_SHARE_KEY = "opensecond:canvas-share";

export function clampCanvasShare(share: number): number {
  if (!Number.isFinite(share)) return CANVAS_SHARE_DEFAULT;
  return Math.min(CANVAS_SHARE_MAX, Math.max(CANVAS_SHARE_MIN, share));
}

function readCanvasShare(): number {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(CANVAS_SHARE_KEY);
    return raw === null ? CANVAS_SHARE_DEFAULT : clampCanvasShare(Number.parseFloat(raw));
  } catch {
    return CANVAS_SHARE_DEFAULT;
  }
}

function writeCanvasShare(share: number): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(CANVAS_SHARE_KEY, String(clampCanvasShare(share)));
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** A callback ref and the width of the box it is set on, kept current (0 until it has been measured). */
function useMeasuredWidth(): [(node: HTMLDivElement | null) => void, number] {
  const [node, setNode] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    if (!node || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(() => setWidth(node.clientWidth));
    observer.observe(node);
    return () => observer.disconnect();
  }, [node]);
  return [setNode, width];
}

export interface ReportSplitPaneProps {
  onOpenExternal: (url: string) => void;
  children: ReactNode;
}

/**
 * The HTML report canvas beside the chat: a resizable 40/60 split with a hairline divider, or a right sheet over the
 * chat when the window is narrower than 1100px.
 */
export function ReportSplitPane({ onOpenExternal, children }: ReportSplitPaneProps) {
  const store = useWorkspaceStoreApi();
  const report = useWorkspace((s) => s.reportPane);
  const { scheme } = useTheme();
  const [boxRef, measured] = useMeasuredWidth();
  const [share, setShare] = useState(readCanvasShare);

  if (!report) {
    return (
      <div ref={boxRef} className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {children}
      </div>
    );
  }

  const externalHttpUrl = /^https?:\/\//i.test(report.url) ? report.url : null;
  const themedSrcDoc = report.html ? applySchemeToHtmlDoc(report.html, scheme) : "";

  const panelHeader = (
    <div className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3">
      <div className="min-w-0 flex-1">
        <div className="truncate text-caption font-semibold text-[var(--eh-text)]">{report.title}</div>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <HtmlExportMenu html={report.html} title={report.title} disabled={report.loading || Boolean(report.error) || !report.html} />
        {externalHttpUrl && (
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Open report in browser"
            tooltip="Open in browser"
            icon={<Icon name="external-link" className="h-3.5 w-3.5" />}
            onClick={() => onOpenExternal(externalHttpUrl)}
          />
        )}
        <IconButton
          size="sm"
          variant="ghost"
          aria-label={report.expanded ? "Restore split report" : "Expand report"}
          tooltip={report.expanded ? "Restore split" : "Expand report (⌘⇧↵)"}
          icon={report.expanded ? <Icon name="minimize" className="h-3.5 w-3.5" /> : <Icon name="maximize" className="h-3.5 w-3.5" />}
          onClick={() => store.getState().toggleReportExpanded()}
        />
        <IconButton
          size="sm"
          variant="ghost"
          aria-label="Close report"
          tooltip="Close report (Esc)"
          icon={<Icon name="x" className="h-3.5 w-3.5" />}
          onClick={() => store.getState().closeReport()}
        />
      </div>
    </div>
  );

  const panelBody = (
    <div data-testid="report-panel" className="flex h-full flex-col border-l border-[var(--eh-border)] bg-[var(--eh-bg)]">
      {panelHeader}
      <div className="min-h-0 flex-1 overflow-hidden bg-[var(--eh-bg)]">
        {report.loading ? (
          <div className="flex flex-col gap-3 p-6">
            <Skeleton className="h-6 w-2/3" />
            <Skeleton className="h-4 w-full" />
            <Skeleton className="h-4 w-5/6" />
            <Skeleton className="h-36 w-full" />
          </div>
        ) : report.error ? (
          <div className="p-6 text-list text-[var(--eh-danger)]">{report.error}</div>
        ) : (
          <SandboxedHtmlFrame title={report.title} html={themedSrcDoc} className="h-full w-full border-0 bg-[var(--eh-bg)]" />
        )}
      </div>
    </div>
  );

  if (report.expanded) {
    return (
      <div ref={boxRef} className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {panelBody}
      </div>
    );
  }

  if (measured > 0 && measured < CANVAS_SHEET_BELOW_PX) {
    return (
      <div ref={boxRef} className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        {children}
        <div className="eh-no-drag fixed inset-0 z-50 flex justify-end" data-testid="report-sheet">
          <div aria-hidden="true" onClick={() => store.getState().closeReport()} className="absolute inset-0 bg-[var(--eh-overlay)]" />
          <div
            role="dialog"
            aria-modal="true"
            aria-label={report.title}
            className="relative flex h-full w-[90%] max-w-[448px] flex-col border-l border-[var(--eh-border)] bg-[var(--eh-bg)] shadow-lg"
          >
            {panelBody}
          </div>
        </div>
      </div>
    );
  }

  const total = measured > 0 ? measured : 1280;
  const minPx = Math.ceil(total * CANVAS_SHARE_MIN);
  const maxPx = Math.floor(total * CANVAS_SHARE_MAX);

  return (
    <div ref={boxRef} className="flex min-w-0 flex-1 overflow-hidden">
      <SplitPane
        side="right"
        widthPx={Math.round(total * share)}
        onWidthChange={(w) => {
          setShare(clampCanvasShare(w / total));
          store.getState().setReportWidth(w);
        }}
        onResizeEnd={(w) => writeCanvasShare(w / total)}
        minPx={minPx}
        maxPx={maxPx}
        defaultPx={Math.round(total * CANVAS_SHARE_DEFAULT)}
        minOtherPx={Math.ceil(total * (1 - CANVAS_SHARE_MAX))}
        paneLabel="Resize HTML report panel"
        pane={panelBody}
        className="min-w-0 flex-1"
      >
        {children}
      </SplitPane>
    </div>
  );
}
