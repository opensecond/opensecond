import type { TaskArtifact } from "@/api/types.ts";
import { Icon, useToast } from "@/design-system/index.ts";
import { MediaGallery } from "@/features/tasks/MediaGallery.tsx";
import { HtmlPreviewCard, OutputFiles } from "@/features/tasks/TaskOutputs.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import type { ThreadOutputsBundle } from "./threadPaneHelpers.ts";

export interface ThreadOutputsPanelProps {
  outputs: ThreadOutputsBundle;
  onOpenExternal: (url: string) => void;
}

const BOX_CLS = "rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/40 p-4";

/** Lazy-loaded Outputs panel inside the unified Desktop ThreadPane (HTML reports, media gallery, files, PR links). */
export function ThreadOutputsPanel({ outputs, onOpenExternal }: ThreadOutputsPanelProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();

  const openArtifact = (a: TaskArtifact) => {
    if (/^https?:\/\//i.test(a.url) || a.kind === "link") return onOpenExternal(a.url);
    const s = store.getState();
    if (a.kind === "html" || /\.html?$/i.test(a.name)) {
      s.openReport(a.name, a.url).catch(() => undefined);
      return;
    }
    s.openFileViewer({ name: a.name, url: a.url, kind: a.kind === "video" ? "video" : a.thumb ? "image" : "file" }, "modal");
  };

  if (outputs.totalCount === 0) {
    return (
      <div data-testid="thread-outputs-panel" className={`${BOX_CLS} text-caption text-[var(--eh-text-muted)]`}>
        No outputs attached to this thread yet.
      </div>
    );
  }

  return (
    <div data-testid="thread-outputs-panel" className="flex flex-col gap-3">
      {outputs.prLinks.length > 0 && (
        <section className="flex flex-col gap-1.5">
          <div className="text-caption font-semibold text-[var(--eh-text-muted)]">Links &amp; pull requests</div>
          {outputs.prLinks.map((link) => {
            const isExt = /^https?:\/\//i.test(link.ref);
            return (
              <button
                key={`${link.kind}:${link.ref}`}
                type="button"
                onClick={() => isExt && onOpenExternal(link.ref)}
                className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/40 px-3 py-2 text-left text-list text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
              >
                <Icon name="git-branch" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate font-medium">{link.title ?? link.ref}</span>
                {link.status && <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">{link.status}</span>}
                {isExt && <Icon name="external-link" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />}
              </button>
            );
          })}
        </section>
      )}

      {outputs.preview && <HtmlPreviewCard artifact={outputs.preview} onOpen={() => openArtifact(outputs.preview!)} />}

      {outputs.media.length > 0 && <MediaGallery items={outputs.media} logCount={outputs.logs.length} onOpen={openArtifact} />}

      {outputs.files.length > 0 && (
        <OutputFiles
          files={outputs.files}
          logCount={outputs.logs.length}
          onOpen={openArtifact}
          onCopied={(name) => pushToast({ title: "Copied link", description: name, tone: "info" })}
        />
      )}
    </div>
  );
}
