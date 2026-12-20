import { useEffect, useState } from "react";
import type { SpaceView, StarterRulePreset } from "@/api/types.ts";
import { Button, Dialog, Icon, Input, LogoTile, Select, cn, useToast } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { markForConnector } from "./connectorMarks.ts";
import { addPreviewAccount, type PreviewMultiAccountEntry } from "./previewMultiAccount.ts";

const PRESET_LABELS = ["Personal", "Work", "Family", "Side project"] as const;
const FLOW_POLL_MS = 1_500;

export interface ExistingAccountOption {
  id: string;
  label: string;
  summary: string;
}

export interface AddSecondAccountDialogProps {
  open: boolean;
  connector: string;
  connectorTitle: string;
  existingAccounts: readonly ExistingAccountOption[];
  spaces: readonly SpaceView[];
  projectSuggestions: readonly string[];
  previewEmailHint?: string;
  onClose: () => void;
  onAdded?: (createdId?: string, previewEntry?: PreviewMultiAccountEntry) => void;
}

/**
 * Approved C3 wizard: label chips (`Personal`, `Work`, `Family`, `Side project`, `+ Your own`),
 * starter rules (`Careful: read only` vs `Same as <existing>`), space/project assignment, and submit.
 */
export function AddSecondAccountDialog({
  open,
  connector,
  connectorTitle,
  existingAccounts,
  spaces,
  projectSuggestions,
  previewEmailHint = "work@example.com",
  onClose,
  onAdded,
}: AddSecondAccountDialogProps) {
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const isLive = Boolean(!isPreview && client);
  const { pushToast } = useToast();

  const [selectedChip, setSelectedChip] = useState<string>("Work");
  const [customMode, setCustomMode] = useState(false);
  const [customLabel, setCustomLabel] = useState("");
  const [emailInput, setEmailInput] = useState(previewEmailHint);
  const [starterRules, setStarterRules] = useState<StarterRulePreset>("read_only");
  const [copyFromId, setCopyFromId] = useState<string>(existingAccounts[0]?.id ?? "");
  const [selectedUses, setSelectedUses] = useState<string[]>(() => projectSuggestions.slice(0, 2));
  const [busy, setBusy] = useState(false);
  const [flowId, setFlowId] = useState<string | null>(null);
  const [flowUrl, setFlowUrl] = useState<string | null>(null);
  const [pollTick, setPollTick] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setSelectedChip("Work");
    setCustomMode(false);
    setCustomLabel("");
    setEmailInput(previewEmailHint);
    setStarterRules("read_only");
    setCopyFromId(existingAccounts[0]?.id ?? "");
    setSelectedUses(projectSuggestions.slice(0, 2));
    setBusy(false);
    setFlowId(null);
    setFlowUrl(null);
    setError(null);
  }, [existingAccounts, open, previewEmailHint, projectSuggestions]);

  // Poll live auth-broker flow once started.
  useEffect(() => {
    if (!open || !isLive || !client || !flowId) return undefined;
    let active = true;
    const timer = window.setTimeout(() => {
      client
        .getConnectionFlow(flowId)
        .then((next) => {
          if (!active) return;
          if (next.state === "completed") {
            pushToast({ tone: "success", title: "Account added" });
            onAdded?.(next.connectionId);
            onClose();
          } else if (next.state === "failed" || next.state === "expired") {
            setError(next.error || "Sign-in did not finish. Try again.");
            setFlowId(null);
            setBusy(false);
          } else {
            setPollTick((t) => t + 1);
          }
        })
        .catch(() => {
          if (active) setPollTick((t) => t + 1);
        });
    }, FLOW_POLL_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [client, flowId, isLive, onAdded, onClose, open, pollTick, pushToast]);

  const finalLabel = (customMode ? customLabel : selectedChip).trim() || "Account";
  const copySource = existingAccounts.find((a) => a.id === copyFromId) ?? existingAccounts[0];
  const mark = markForConnector(connector);
  const useChoices = Array.from(new Set([...projectSuggestions, ...spaces.map((s) => s.name)]));

  const toggleUse = (item: string) => {
    setSelectedUses((prev) => (prev.includes(item) ? prev.filter((x) => x !== item) : [...prev, item]));
  };

  const handleSubmit = async () => {
    const label = finalLabel;
    const slug = label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 32);

    const matchedSpaceIds = spaces.filter((s) => selectedUses.includes(s.name)).map((s) => s.id);
    const chosenProjects = selectedUses.filter((u) => !spaces.some((s) => s.name === u));

    if (!isLive || !client) {
      const created = addPreviewAccount({
        connector,
        connectorTitle,
        label,
        email: emailInput.trim() || previewEmailHint,
        starterRules,
        ...(starterRules === "copy_from" && copySource ? { copyRulesFrom: copySource.id } : {}),
        projects: selectedUses,
        spaceIds: matchedSpaceIds.length > 0 ? matchedSpaceIds : [1],
      });
      pushToast({ tone: "success", title: `${label} account added` });
      onAdded?.(created.id, created);
      onClose();
      return;
    }

    setBusy(true);
    setError(null);
    try {
      const flow = await client.startOAuthConnection({
        connector,
        ...(slug ? { name: slug } : {}),
        label,
        ...(matchedSpaceIds.length > 0 ? { spaces: matchedSpaceIds } : {}),
        send: starterRules === "copy_from" && connector === "gmail",
        starterRules,
        ...(starterRules === "copy_from" && copySource ? { copyRulesFrom: copySource.id } : {}),
        ...(chosenProjects.length > 0 ? { projects: chosenProjects } : {}),
      });
      setFlowId(flow.flowId);
      setFlowUrl(flow.authorizeUrl);
      getDesktopBridge()
        .shell.openExternal(flow.authorizeUrl)
        .catch(() => undefined);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not add account.");
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      size="md"
      title={`You signed in to a second ${connectorTitle}`}
      description="Tell your assistant what this one is for"
      data-testid="add-second-account-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy && !flowId}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="add-account-submit"
            loading={busy}
            disabled={customMode && customLabel.trim().length === 0}
            onClick={() => {
              handleSubmit().catch(() => undefined);
            }}
          >
            {flowId ? "Waiting for sign-in…" : `Add ${finalLabel} account`}
          </Button>
        </>
      }
    >
      <div className="space-y-5">
        <div className="flex items-center gap-3">
          <LogoTile src={mark.logo} mono={mark.mono} size="sm" className="h-11 w-11 rounded-[var(--eh-radius-md)]">
            <Icon name={mark.icon ?? "mail"} className="h-5 w-5" />
          </LogoTile>
          <div className="min-w-0 flex-1 text-caption text-[var(--eh-text-faint)]">
            {isLive ? "You will finish signing in in your browser after clicking add." : "Preview account ready to configure."}
          </div>
        </div>

        <div>
          <div className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Account</div>
          <div className="flex items-center gap-3 rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)] px-3.5 py-3">
            <span className="grid h-9 w-9 shrink-0 place-items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] text-caption font-semibold text-[var(--eh-text-muted)]">
              {finalLabel.charAt(0).toUpperCase() || "A"}
            </span>
            <span className="min-w-0 flex-1 text-list text-[var(--eh-text-muted)]">
              {isLive ? (
                <Input
                  aria-label="Account email hint"
                  placeholder="work@example.com"
                  value={emailInput}
                  onChange={(e) => setEmailInput(e.target.value)}
                />
              ) : (
                `${emailInput} · Google Workspace`
              )}
            </span>
          </div>
        </div>

        <div>
          <div className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Call it</div>
          <div data-testid="add-account-label-chips" className="flex flex-wrap gap-2">
            {PRESET_LABELS.map((chip) => {
              const active = !customMode && selectedChip === chip;
              return (
                <button
                  key={chip}
                  type="button"
                  data-testid={`add-account-label-${chip.toLowerCase().replace(/\s+/g, "-")}`}
                  aria-pressed={active}
                  onClick={() => {
                    setCustomMode(false);
                    setSelectedChip(chip);
                  }}
                  className={cn(
                    "inline-flex h-8 items-center rounded-full border px-3.5 text-list transition-colors",
                    active
                      ? "border-[var(--eh-text)] bg-[var(--eh-text)] font-semibold text-[var(--eh-bg)]"
                      : "border-[var(--eh-border)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)]",
                  )}
                >
                  {chip}
                </button>
              );
            })}
            <button
              type="button"
              data-testid="add-account-label-custom-toggle"
              aria-pressed={customMode}
              onClick={() => setCustomMode(true)}
              className={cn(
                "inline-flex h-8 items-center rounded-full border px-3.5 text-list transition-colors",
                customMode
                  ? "border-[var(--eh-text)] bg-[var(--eh-text)] font-semibold text-[var(--eh-bg)]"
                  : "border-[var(--eh-border)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)]",
              )}
            >
              + Your own
            </button>
          </div>
          {customMode && (
            <div className="mt-2.5">
              <Input
                data-testid="add-account-custom-label"
                aria-label="Custom account label"
                placeholder="e.g. Rental property"
                value={customLabel}
                onChange={(e) => setCustomLabel(e.target.value)}
                maxLength={80}
              />
            </div>
          )}
        </div>

        <div>
          <div className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
            Start with these rules
          </div>
          <div role="radiogroup" aria-label="Starter rules" className="space-y-2">
            <button
              type="button"
              role="radio"
              aria-checked={starterRules === "read_only"}
              data-testid="starter-rule-read-only"
              onClick={() => setStarterRules("read_only")}
              className={cn(
                "flex w-full items-start gap-3 rounded-[var(--eh-radius-md)] border px-3.5 py-3 text-left transition-colors",
                starterRules === "read_only"
                  ? "border-[var(--eh-text)]"
                  : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
              )}
            >
              <span
                className={cn(
                  "mt-0.5 h-4 w-4 shrink-0 rounded-full",
                  starterRules === "read_only" ? "border-[5px] border-[var(--eh-text)]" : "border-[1.5px] border-[var(--eh-text-faint)]",
                )}
              />
              <span>
                <b className="block text-list font-semibold text-[var(--eh-text)]">Careful: read only</b>
                <span className="text-caption text-[var(--eh-text-faint)]">
                  Suggested for work accounts. It can read and search, never draft or send.
                </span>
              </span>
            </button>

            {copySource && (
              <button
                type="button"
                role="radio"
                aria-checked={starterRules === "copy_from"}
                data-testid="starter-rule-copy-from"
                onClick={() => setStarterRules("copy_from")}
                className={cn(
                  "flex w-full items-start gap-3 rounded-[var(--eh-radius-md)] border px-3.5 py-3 text-left transition-colors",
                  starterRules === "copy_from"
                    ? "border-[var(--eh-text)]"
                    : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
                )}
              >
                <span
                  className={cn(
                    "mt-0.5 h-4 w-4 shrink-0 rounded-full",
                    starterRules === "copy_from" ? "border-[5px] border-[var(--eh-text)]" : "border-[1.5px] border-[var(--eh-text-faint)]",
                  )}
                />
                <span className="min-w-0 flex-1">
                  <b className="block text-list font-semibold text-[var(--eh-text)]">Same as {copySource.label}</b>
                  <span className="text-caption text-[var(--eh-text-faint)]">{copySource.summary}</span>
                </span>
              </button>
            )}

            {starterRules === "copy_from" && existingAccounts.length > 1 && (
              <div className="pl-7">
                <Select
                  options={existingAccounts.map((a) => ({ value: a.id, label: a.label }))}
                  value={copySource?.id ?? ""}
                  onChange={setCopyFromId}
                />
              </div>
            )}
          </div>
        </div>

        {useChoices.length > 0 && (
          <div>
            <div className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Use it for</div>
            <div data-testid="add-account-use-chips" className="flex flex-wrap gap-2">
              {useChoices.map((item) => {
                const active = selectedUses.includes(item);
                return (
                  <button
                    key={item}
                    type="button"
                    aria-pressed={active}
                    onClick={() => toggleUse(item)}
                    className={cn(
                      "inline-flex h-8 items-center rounded-full border px-3.5 text-list transition-colors",
                      active
                        ? "border-[var(--eh-text)] bg-[var(--eh-text)] font-semibold text-[var(--eh-bg)]"
                        : "border-[var(--eh-border)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)]",
                    )}
                  >
                    {item}
                  </button>
                );
              })}
            </div>
          </div>
        )}

        {flowUrl && (
          <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3 text-caption">
            <span className="text-[var(--eh-text-muted)]">Complete sign-in in your browser.</span>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                getDesktopBridge()
                  .shell.openExternal(flowUrl)
                  .catch(() => undefined);
              }}
            >
              Open sign-in page
            </Button>
          </div>
        )}

        {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}
      </div>
    </Dialog>
  );
}
