import { useLayoutEffect, useRef, useState } from "react";
import type { QueuedMessage } from "@/api/types.ts";
import { IconButton, useToast, Icon } from "@/design-system/index.ts";

export interface QueuedMessagesTrayProps {
  queued: readonly QueuedMessage[];
  onRunNow: (messageId: number) => Promise<void>;
  onCancel: (messageId: number) => Promise<void>;
  onEdit: (messageId: number, text: string) => Promise<void>;
}

const ACTION_CLASS =
  "inline-flex h-6 items-center gap-1 rounded-[var(--eh-radius-sm)] px-2 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]";

/**
 * Compact stacked tray directly above the composer showing messages queued behind the active turn.
 * A queued message lives only here until its turn starts; Edit changes its text in place without
 * touching the composer's draft.
 */
export function QueuedMessagesTray({ queued, onRunNow, onCancel, onEdit }: QueuedMessagesTrayProps) {
  const { pushToast } = useToast();
  const [editing, setEditing] = useState<{ id: number; draft: string } | null>(null);
  const [saving, setSaving] = useState(false);

  if (queued.length === 0) return null;

  const failed = (title: string) => (err: unknown) => {
    pushToast({ title, description: err instanceof Error ? err.message : "Request failed", tone: "danger" });
  };

  const save = (item: QueuedMessage, draft: string) => {
    if (draft === (item.fullText ?? item.text)) {
      setEditing(null);
      return;
    }
    setSaving(true);
    onEdit(item.id, draft)
      .then(() => setEditing(null))
      .catch(failed("Failed to edit queued message"))
      .finally(() => setSaving(false));
  };

  return (
    <div className="eh-tray-grid shrink-0 px-5 pt-1.5 pb-1" data-open="true">
      <div className="min-h-0 overflow-hidden">
        <div
          data-testid="queued-messages-tray"
          className="eh-msg-send mx-auto flex w-full max-w-column flex-col gap-1.5 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3 py-2"
        >
          <div className="flex items-center gap-1.5 px-1 text-micro font-medium text-[var(--eh-text-faint)]">
            <Icon name="clock" className="h-3 w-3 text-[var(--eh-text)]" aria-hidden="true" />
            <span className="tabular-nums">Queued · {queued.length}</span>
          </div>

          <div className="flex flex-col gap-1">
            {queued.map((item, idx) => {
              const isEditing = editing?.id === item.id;
              return (
                <div
                  key={item.id}
                  data-testid={`queued-item-${item.id}`}
                  className="eh-msg-send group flex items-center gap-2 rounded-[var(--eh-radius-md)] px-2 py-1 transition-colors duration-[var(--motion-fast)] hover:bg-[var(--eh-bg)]/80"
                >
                  <span className="font-mono text-micro tabular-nums text-[var(--eh-text-faint)]">{idx + 1}.</span>
                  {isEditing ? (
                    <QueuedEditor
                      label={`Edit queued message ${idx + 1}`}
                      value={editing.draft}
                      disabled={saving}
                      onChange={(draft) => setEditing({ id: item.id, draft })}
                      onSave={() => save(item, editing.draft)}
                      onDiscard={() => setEditing(null)}
                    />
                  ) : (
                    <span className="min-w-0 flex-1 truncate text-caption text-[var(--eh-text)]">{item.text}</span>
                  )}
                  <div className="flex shrink-0 items-center gap-0.5 opacity-80 transition-opacity duration-[var(--motion-fast)] group-hover:opacity-100 focus-within:opacity-100">
                    {isEditing ? (
                      <>
                        <button type="button" disabled={saving} onClick={() => save(item, editing.draft)} className={ACTION_CLASS}>
                          <Icon name="check" className="h-2.5 w-2.5" aria-hidden="true" />
                          <span>Save</span>
                        </button>
                        <button type="button" disabled={saving} onClick={() => setEditing(null)} className={ACTION_CLASS}>
                          <span>Cancel</span>
                        </button>
                      </>
                    ) : (
                      <>
                        <button
                          type="button"
                          aria-label={`Edit queued message ${idx + 1}`}
                          onClick={() => setEditing({ id: item.id, draft: item.fullText ?? item.text })}
                          className={ACTION_CLASS}
                        >
                          <Icon name="edit" className="h-2.5 w-2.5" aria-hidden="true" />
                          <span>Edit</span>
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            onRunNow(item.id).catch(failed("Failed to run queued message"));
                          }}
                          className={ACTION_CLASS}
                        >
                          <Icon name="play" className="h-2.5 w-2.5" aria-hidden="true" />
                          <span>Run now</span>
                        </button>
                        <IconButton
                          size="sm"
                          variant="ghost"
                          aria-label={`Cancel queued message ${idx + 1}`}
                          tooltip="Cancel"
                          icon={<Icon name="x" className="h-3 w-3" />}
                          onClick={() => {
                            onCancel(item.id).catch(failed("Failed to cancel queued message"));
                          }}
                        />
                      </>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}

/** The inline editor: grows with its text; Enter saves, Shift+Enter breaks the line, Esc discards. */
function QueuedEditor({
  label,
  value,
  disabled,
  onChange,
  onSave,
  onDiscard,
}: {
  label: string;
  value: string;
  disabled: boolean;
  onChange: (value: string) => void;
  onSave: () => void;
  onDiscard: () => void;
}) {
  const ref = useRef<HTMLTextAreaElement | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);
  return (
    <textarea
      ref={ref}
      rows={1}
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        // The editor's keys are its own: none reaches the composer or the window's shortcuts.
        e.stopPropagation();
        if (e.key === "Escape") {
          e.preventDefault();
          onDiscard();
        } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
          e.preventDefault();
          onSave();
        }
      }}
      style={{ maxHeight: 160 }}
      className="min-w-0 flex-1 resize-none rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2 py-1 text-caption text-[var(--eh-text)] outline-none"
    />
  );
}
