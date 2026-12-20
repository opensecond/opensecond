import { useState } from "react";
import type { AccountPickerBlock } from "@/api/types.ts";
import { Button, Checkbox, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { setPreviewProjectDefault } from "@/features/connections/previewMultiAccount.ts";

export interface AccountPickerCardProps {
  block: AccountPickerBlock;
}

/**
 * Approved C4 inline `Needs you` card asking which connected account of a connector to act with.
 * Persists `"Always use this account for the <Project> project"` to `PATCH /api/connections/connectors/{connector}/routing`.
 */
export function AccountPickerCard({ block }: AccountPickerCardProps) {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const { pushToast } = useToast();

  const defaultOption = block.options.find((o) => o.recommended) ?? block.options[0];
  const [selectedId, setSelectedId] = useState<string>(block.resolvedConnectionId ?? defaultOption?.connectionId ?? "");
  const [rememberForProject, setRememberForProject] = useState<boolean>(Boolean(block.projectKey));
  const [showPreview, setShowPreview] = useState<boolean>(false);
  const [saving, setSaving] = useState<boolean>(false);
  const [resolvedId, setResolvedId] = useState<string | null>(block.resolvedConnectionId ?? null);

  const selected = block.options.find((o) => o.connectionId === selectedId) ?? block.options[0];
  const actionVerb = block.actionVerb || "Send from";
  const previewLabel = block.previewLabel || "Show the email";
  const projectDisplay = block.projectLabel || block.projectKey;

  if (resolvedId) {
    const chosen = block.options.find((o) => o.connectionId === resolvedId);
    return (
      <div
        data-testid="account-picker-resolved"
        className="mt-3 flex flex-wrap items-center gap-2 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-4 py-3 text-caption text-[var(--eh-text-muted)]"
      >
        <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
        <b className="font-semibold text-[var(--eh-text)]">
          {actionVerb} {chosen?.label ?? resolvedId}
        </b>
        {rememberForProject && projectDisplay && <span>· remembered for {projectDisplay}</span>}
      </div>
    );
  }

  const handleConfirm = async () => {
    if (!selected) return;
    const client = store.getState().getClient();
    setSaving(true);
    try {
      if (rememberForProject && block.projectKey) {
        if (!isPreview && client) {
          await client.patchConnectorRouting(block.connector, {
            setProjectDefaults: { [block.projectKey]: selected.connectionId },
          });
        } else {
          setPreviewProjectDefault(block.connector, block.projectKey, selected.connectionId);
        }
      }
      if (!isPreview && client && block.approvalId && block.approvalPayloadHash) {
        await client.decideApproval(block.approvalId, "approve", block.approvalPayloadHash);
        await store.getState().refreshRoomState();
      }
      setResolvedId(selected.connectionId);
      pushToast({
        tone: "success",
        title: `${actionVerb} ${selected.label}`,
        ...(rememberForProject && projectDisplay ? { description: `Saved default for ${projectDisplay}` } : {}),
      });
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "Could not save account choice",
        description: err instanceof Error ? err.message : undefined,
      });
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      data-testid="account-picker-card"
      role="group"
      aria-label={`Needs you · ${block.connectorLabel}`}
      className="mt-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-text)] bg-[var(--eh-card-bg)] p-[18px]"
    >
      <div className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
        Needs you · {block.connectorLabel}
      </div>
      <div className="mt-1.5 text-card-title font-semibold text-[var(--eh-text)]">{block.question}</div>
      {block.summary && <div className="mt-1 text-caption leading-[1.55] text-[var(--eh-text-muted)]">{block.summary}</div>}

      <div role="radiogroup" aria-label={block.question} className="mt-2.5 space-y-2.5">
        {block.options.map((opt) => {
          const active = opt.connectionId === selected?.connectionId;
          return (
            <button
              key={opt.connectionId}
              type="button"
              role="radio"
              aria-checked={active}
              data-testid={`account-picker-option-${opt.connectionId}`}
              onClick={() => setSelectedId(opt.connectionId)}
              className={cn(
                "flex w-full items-center gap-3 rounded-[var(--eh-radius-md)] border px-3.5 py-3 text-left transition-colors",
                active
                  ? "border-[var(--eh-text)] bg-[var(--eh-surface-raised)]"
                  : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
              )}
            >
              <span
                className={cn(
                  "h-4 w-4 shrink-0 rounded-full",
                  active ? "border-[5px] border-[var(--eh-text)]" : "border-[1.5px] border-[var(--eh-text-faint)]",
                )}
              />
              <span className="min-w-0 flex-1 text-list font-semibold text-[var(--eh-text)]">
                {opt.label}
                {opt.account && <span className="mt-0.5 block text-caption font-normal text-[var(--eh-text-faint)]">{opt.account}</span>}
              </span>
              {opt.reason && <span className="shrink-0 text-right text-caption text-[var(--eh-text-muted)]">{opt.reason}</span>}
            </button>
          );
        })}
      </div>

      {showPreview && block.previewBody && (
        <pre
          data-testid="account-picker-preview-body"
          className="mt-3 whitespace-pre-wrap rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 font-sans text-caption leading-[1.6] text-[var(--eh-text-muted)]"
        >
          {block.previewBody}
        </pre>
      )}

      {block.projectKey && (
        <div className="mt-3.5">
          <Checkbox
            data-testid="account-picker-remember"
            checked={rememberForProject}
            onCheckedChange={(checked) => setRememberForProject(Boolean(checked))}
            label={`Always use this account for the ${projectDisplay} project`}
          />
        </div>
      )}

      <div className="mt-4 flex flex-wrap gap-2.5">
        <Button
          variant="primary"
          size="lg"
          data-testid="account-picker-confirm"
          loading={saving}
          disabled={!selected}
          onClick={() => {
            handleConfirm().catch(() => undefined);
          }}
        >
          {actionVerb} {selected?.label ?? "account"}
        </Button>
        {block.previewBody && (
          <Button variant="secondary" size="lg" data-testid="account-picker-preview-toggle" onClick={() => setShowPreview((v) => !v)}>
            {showPreview ? "Hide the email" : previewLabel}
          </Button>
        )}
      </div>
    </div>
  );
}
