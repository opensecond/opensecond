import { useState } from "react";
import type { AccountPickerBlock } from "@/api/types.ts";
import { Button, Checkbox, Icon, LogoTile, cn, useToast } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { setPreviewProjectDefault } from "@/features/connections/previewMultiAccount.ts";

export interface AccountPickerCardProps {
  block: AccountPickerBlock;
}

/**
 * The inline card (W1.1) asking which connected account of a connector to act with: the two accounts side by side, the
 * one picked ringed in ink, and the sun "Yes" to go ahead.
 * Persists `"Always use this account for the <Project> project"` to `PATCH /api/connections/connectors/{connector}/routing`.
 */
export function AccountPickerCard({ block }: AccountPickerCardProps) {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const { pushToast } = useToast();

  const options = block.options ?? [];
  const defaultOption = options.find((o) => o.recommended) ?? options[0];
  const [selectedId, setSelectedId] = useState<string>(block.resolvedConnectionId ?? defaultOption?.connectionId ?? "");
  const [rememberForProject, setRememberForProject] = useState<boolean>(Boolean(block.projectKey));
  const [showPreview, setShowPreview] = useState<boolean>(false);
  const [saving, setSaving] = useState<boolean>(false);
  const [resolvedId, setResolvedId] = useState<string | null>(block.resolvedConnectionId ?? null);

  const selected = options.find((o) => o.connectionId === selectedId) ?? options[0];
  const actionVerb = block.actionVerb || "Send from";
  const previewLabel = block.previewLabel || "Show the email";
  const projectDisplay = block.projectLabel || block.projectKey;

  if (resolvedId) {
    const chosen = options.find((o) => o.connectionId === resolvedId);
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

  const mark = markForConnector(block.connector);

  return (
    <div
      data-testid="account-picker-card"
      role="group"
      aria-label={`Waiting on you · ${block.connectorLabel}`}
      className="mt-1 rounded-[18px] border border-[var(--eh-border-subtle)] bg-[var(--eh-sidebar-bg)] px-[18px] pt-4 pb-[18px]"
    >
      <div className="flex items-center gap-3">
        <LogoTile src={mark.logo} size="md" className="border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]">
          {mark.logo ? null : <Icon name={mark.icon ?? "plug"} className="h-4 w-4" />}
        </LogoTile>
        <div className="min-w-0">
          <div className="text-section-title font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{block.question}</div>
          {block.summary && <div className="truncate text-list text-[var(--eh-text-muted)]">{block.summary}</div>}
        </div>
        <span className="ml-auto inline-flex shrink-0 items-center gap-[7px] self-start text-meta font-medium text-[var(--eh-text-muted)]">
          <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-sun)]" />
          Waiting on you
        </span>
      </div>

      <div role="radiogroup" aria-label={block.question} className="mt-3.5 grid grid-cols-2 gap-2.5">
        {options.map((opt) => {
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
                "flex min-w-0 items-start gap-[11px] rounded-[13px] border bg-[var(--eh-card-bg)] px-3.5 py-3 text-left text-list leading-[1.45] text-[var(--eh-text-muted)] transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
                active
                  ? "border-[var(--eh-text)] shadow-[inset_0_0_0_1px_var(--eh-text)]"
                  : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
              )}
            >
              <span
                aria-hidden="true"
                className={cn(
                  "mt-0.5 h-4 w-4 shrink-0 rounded-full",
                  active ? "border-[5px] border-[var(--eh-text)]" : "border-[1.5px] border-[var(--eh-border-heavy)]",
                )}
              />
              <span className="min-w-0 flex-1">
                <span className="block text-row font-semibold text-[var(--eh-text)]">{opt.label}</span>
                {opt.account && <span className="block truncate">{opt.account}</span>}
                {opt.reason && <span className="block">{opt.reason}</span>}
              </span>
            </button>
          );
        })}
      </div>

      {showPreview && block.previewBody && (
        <pre
          data-testid="account-picker-preview-body"
          className="mt-3 whitespace-pre-wrap rounded-[13px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-3 font-sans text-caption leading-[1.6] text-[var(--eh-text-muted)]"
        >
          {block.previewBody}
        </pre>
      )}

      {block.projectKey && (
        <div className="mt-[13px] text-tab text-[var(--eh-text-muted)]">
          <Checkbox
            data-testid="account-picker-remember"
            checked={rememberForProject}
            onCheckedChange={(checked) => setRememberForProject(Boolean(checked))}
            label={`Always use ${selected?.label ?? "this account"} for ${projectDisplay}`}
          />
        </div>
      )}

      <div className="mt-3.5 flex flex-wrap gap-2">
        <Button
          variant="yes"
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
