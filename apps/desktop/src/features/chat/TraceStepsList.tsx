import { useState } from "react";
import type { LiveStep, TraceSummary } from "@/api/types.ts";
import { detailText, maskSecrets, shortText } from "@opensecond/tool-lines";
import { Badge, Button, Icon } from "@/design-system/index.ts";

/** Format trace counts into a compact summary string. */
export function formatTraceSummary(summary: TraceSummary): string {
  return `${summary.steps} steps · ${summary.files} files · +${summary.added}/-${summary.removed}`;
}

interface TraceStepsListProps {
  steps: LiveStep[];
  cut?: boolean;
  sessionId?: string | null;
  onOpenSession?: (sessionId: string) => void;
}

/** Shared glass-box tool step list used in TraceDrawer and inline task turns. */
export function TraceStepsList({ steps, cut, sessionId, onOpenSession }: TraceStepsListProps) {
  // Each step is its line; its command, files, diff and output open with "Show details", output short until "Show all".
  const [openDetails, setOpenDetails] = useState<Record<string, boolean>>({});
  const [openAll, setOpenAll] = useState<Record<string, boolean>>({});

  return (
    <div className="flex flex-col gap-2.5">
      {sessionId && onOpenSession && (
        <div className="flex items-center justify-between gap-2 text-caption text-[var(--eh-text-muted)]">
          <span className="truncate font-mono">Session {sessionId}</span>
          <Button size="sm" variant="ghost" onClick={() => onOpenSession(sessionId)}>
            Open session
          </Button>
        </div>
      )}

      {steps.map((step) => {
        const hasDiff = Boolean(step.detail?.diff);
        const detailsOpen = Boolean(openDetails[step.id]);
        return (
          <div key={step.id} className="rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                {step.status === "failed" ? (
                  <Icon name="x-circle" className="h-4 w-4 shrink-0 text-[var(--eh-danger)]" />
                ) : (
                  <Icon name="check-circle" className="h-4 w-4 shrink-0 text-[var(--eh-success)]" />
                )}
                <span className="truncate text-list font-medium text-[var(--eh-text)]">{maskSecrets(step.label)}</span>
              </div>
              <Badge tone="neutral" variant="soft">
                {step.kind}
              </Badge>
            </div>

            {(step.detail?.command || step.detail?.output || hasDiff || step.detail?.files?.length) && (
              <button
                type="button"
                aria-expanded={detailsOpen}
                onClick={() => setOpenDetails((prev) => ({ ...prev, [step.id]: !prev[step.id] }))}
                className="mt-1.5 text-micro font-medium text-[var(--eh-text)] hover:underline"
              >
                {detailsOpen ? "Hide details" : "Show details"}
              </button>
            )}

            {detailsOpen && step.detail?.command && (
              <div className="mt-2 flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] bg-[var(--eh-bg)] px-2.5 py-1.5 font-mono text-caption text-[var(--eh-text)]">
                <Icon name="terminal" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />
                <span className="truncate">{maskSecrets(step.detail.command)}</span>
                {typeof step.detail.exit === "number" && (
                  <Badge tone={step.detail.exit === 0 ? "success" : "danger"} variant="soft" className="ml-auto">
                    exit {step.detail.exit}
                  </Badge>
                )}
              </div>
            )}

            {detailsOpen && step.detail?.files && step.detail.files.length > 0 && (
              <div className="mt-2 flex flex-col gap-1">
                {step.detail.files.map((f) => (
                  <div key={f.path} className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                    <Icon name="file-text" className="h-3 w-3 shrink-0" />
                    <span className="truncate font-mono">{maskSecrets(f.path)}</span>
                    {(f.added || f.removed) && (
                      <span className="ml-auto font-mono text-micro tabular-nums">
                        +{f.added ?? 0} / -{f.removed ?? 0}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            )}

            {detailsOpen && hasDiff && (
              <pre className="mt-2 max-h-40 overflow-auto rounded-[var(--eh-radius-sm)] bg-[var(--eh-bg)] p-2 font-mono text-micro text-[var(--eh-text-muted)]">
                {detailText(step.detail?.diff ?? "")}
              </pre>
            )}

            {detailsOpen && step.detail?.output && (
              <TraceOutput
                text={detailText(step.detail.output)}
                all={Boolean(openAll[step.id])}
                onAll={() => setOpenAll((p) => ({ ...p, [step.id]: !p[step.id] }))}
              />
            )}
          </div>
        );
      })}

      {cut && <p className="text-micro text-[var(--eh-text-faint)]">Trace output truncated for size.</p>}
    </div>
  );
}

/** A step's output, cleaned and masked, its first lines until "Show all". */
function TraceOutput({ text, all, onAll }: { text: string; all: boolean; onAll: () => void }) {
  const short = shortText(text);
  return (
    <>
      <pre className="mt-2 max-h-40 overflow-auto rounded-[var(--eh-radius-sm)] bg-[var(--eh-bg)] p-2 font-mono text-micro text-[var(--eh-text-muted)]">
        {all ? text : short.text}
      </pre>
      {short.more && (
        <button type="button" onClick={onAll} className="mt-1 text-micro font-medium text-[var(--eh-text)] hover:underline">
          {all ? "Show less" : "Show all"}
        </button>
      )}
    </>
  );
}
