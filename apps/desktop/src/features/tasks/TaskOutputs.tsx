import { useEffect, useState } from "react";
import type { TaskArtifact } from "@/api/types.ts";
import { Button, Icon, useTheme } from "@/design-system/index.ts";
import { injectColorSchemeStyle } from "@/features/fileViewer/fileViewerUtils.ts";
import { SandboxedHtmlFrame } from "@/features/fileViewer/SandboxedHtmlFrame.tsx";
import { copyToClipboard, fireAndForget, formatRelativeTime, usePhase3Client } from "@/features/phase3Data.ts";

const MUTED = "text-caption text-[var(--eh-text-muted)]";

/** An HTML deliverable, live in a sandboxed frame: read it in place, expand it, or open it whole. */
export function HtmlPreviewCard({ artifact, onOpen }: { artifact: TaskArtifact; onOpen: () => void }) {
  const client = usePhase3Client();
  const { scheme } = useTheme();
  const [html, setHtml] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [expanded, setExpanded] = useState(false);

  useEffect(() => {
    setHtml(null);
    setFailed(false);
    if (!client || typeof client.fetchText !== "function" || !artifact.url) return undefined;
    const ctrl = new AbortController();
    client
      .fetchText(artifact.url, ctrl.signal)
      .then((text) => !ctrl.signal.aborted && setHtml(text))
      .catch(() => !ctrl.signal.aborted && setFailed(true));
    return () => ctrl.abort();
  }, [artifact.url, client]);

  return (
    <section
      data-testid={`task-result-file-${artifact.id}`}
      data-preview="html"
      className="overflow-hidden rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]"
    >
      <div className="flex items-center gap-3 px-3.5 py-2.5">
        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--eh-radius-md)] bg-[var(--eh-control-fill)] text-[var(--eh-text-muted)]">
          <Icon name="globe" className="h-4 w-4" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">{artifact.name}</div>
          <div className={`truncate ${MUTED}`}>HTML report{artifact.caption ? ` · ${artifact.caption}` : ""}</div>
        </div>
        <Button
          size="sm"
          variant="ghost"
          iconLeft={<Icon name={expanded ? "minimize" : "maximize"} className="h-3.5 w-3.5" aria-hidden="true" />}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "Collapse" : "Expand"}
        </Button>
        <Button
          size="sm"
          variant="secondary"
          iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" aria-hidden="true" />}
          onClick={onOpen}
        >
          Open
        </Button>
      </div>
      <div className="border-t border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)]" style={{ height: expanded ? 560 : 260 }}>
        {html !== null ? (
          <SandboxedHtmlFrame title={artifact.name} html={injectColorSchemeStyle(html, scheme)} className="h-full w-full border-0" />
        ) : (
          <div className={`flex h-full items-center justify-center ${MUTED}`}>
            {failed || !client ? "Open it to read" : "Loading preview…"}
          </div>
        )}
      </div>
    </section>
  );
}

/** The task's other files (documents, links, PDFs) as rows to open or copy; logs stay in Activity. */
export function OutputFiles(props: {
  files: readonly TaskArtifact[];
  logCount: number;
  onOpen: (artifact: TaskArtifact) => void;
  onCopied: (name: string) => void;
}) {
  const { files, logCount } = props;
  if (files.length === 0) return null;
  const total = files.length;
  return (
    <section data-testid="task-output-files" className="flex flex-col gap-2.5">
      <div className="flex items-center gap-2 text-caption">
        <span className="font-semibold text-[var(--eh-text-muted)]">Files</span>
        <span className="ml-auto text-[var(--eh-text-faint)]">
          {total} {total === 1 ? "file" : "files"}
          {logCount > 0 ? ` · ${logCount} ${logCount === 1 ? "log" : "logs"} in Activity` : ""}
        </span>
      </div>
      {files.map((art) => (
        <div
          key={art.id}
          data-testid={`task-result-file-${art.id}`}
          className="flex items-center gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2"
        >
          <Icon name="file-text" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-list font-medium text-[var(--eh-text)]">
            {art.name}
            {art.caption && <span className={`${MUTED} font-normal`}> · {art.caption}</span>}
          </span>
          <span className="shrink-0 text-micro text-[var(--eh-text-faint)]">{formatRelativeTime(art.at)}</span>
          <Button size="sm" variant="ghost" onClick={() => props.onOpen(art)}>
            Open
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => fireAndForget(copyToClipboard(art.url).then((ok) => ok && props.onCopied(art.name)))}
          >
            Copy
          </Button>
        </div>
      ))}
    </section>
  );
}
