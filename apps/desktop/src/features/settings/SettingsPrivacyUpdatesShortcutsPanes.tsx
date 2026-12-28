import { useCallback, useEffect, useMemo, useState } from "react";
import type { AgentPermissions, Fact, FactsPage, ForgetPreview, KnownAgentPermissionMode, LoopReport } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Dialog,
  Input,
  ProgressBar,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { bytesToBase64DataUrl } from "@/features/fileViewer/fileViewerUtils.ts";
import { LocalOnlyCard } from "@/features/privacy/LocalOnlyCard.tsx";
import { BuiltinAiCard, ChoiceRow } from "./BuiltinAiCard.tsx";
import { RoomNotificationsOverviewCard } from "@/features/notifications/RoomNotificationsOverviewCard.tsx";
import { DeleteChannelDialog } from "@/features/shell/ChannelDialogs.tsx";
import { canDeleteChannel } from "@/features/shell/channels.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { PREVIEW_FACTS } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { LockSnapshot, UpdaterStatus } from "@/shared/ipc.ts";
import { desktopPerf, getDesktopPerfSnapshot } from "@/state/clientPerf.ts";
import { loadQuietHours, saveQuietHours, type QuietHoursConfig } from "@/state/quietHours.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const EMPTY_FACTS_PAGE: FactsPage = { facts: [], lessons: [], trials: [] };
const NIGHTLY_MEMORY_KEY = "opensecond.memoryNightly.v1";
const CLOSE_TO_TRAY_KEY = "opensecond.closeToTray.v1";

function loadBoolPref(key: string, fallback: boolean): boolean {
  try {
    if (typeof localStorage === "undefined") return fallback;
    const raw = localStorage.getItem(key);
    return raw === "true" ? true : raw === "false" ? false : fallback;
  } catch {
    return fallback;
  }
}

function saveBoolPref(key: string, value: boolean): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, String(value));
  } catch {
    // Non-fatal storage error
  }
}

/** Settings pane: About You facts/memory search, pending confirmation, trials, pin/hide, forget preview, nightly toggle, and ZIP export. */
export function SettingsAboutYouPane() {
  const store = useWorkspaceStoreApi();
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const spaces = useWorkspace((s) => s.spaces);
  const isPreview = connectionMode === "preview";

  const [factsPage, setFactsPage] = useState<FactsPage>(() => (isPreview ? PREVIEW_FACTS : EMPTY_FACTS_PAGE));
  const [query, setQuery] = useState("");
  const [spaceFilter, setSpaceFilter] = useState("");
  const [nightlyEnabled, setNightlyEnabled] = useState(() => loadBoolPref(NIGHTLY_MEMORY_KEY, true));
  const [newFactOpen, setNewFactOpen] = useState(false);
  const [newCategory, setNewCategory] = useState("preferences");
  const [newTitle, setNewTitle] = useState("");
  const [newText, setNewText] = useState("");
  const [forgetPreview, setForgetPreview] = useState<ForgetPreview | null>(null);
  const [exporting, setExporting] = useState(false);
  const nonAgentSpaces = useMemo(() => spaces.filter((s) => s.id !== 1 && s.kind !== "agent"), [spaces]);

  const loadFacts = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setFactsPage(isPreview ? PREVIEW_FACTS : EMPTY_FACTS_PAGE);
      return;
    }
    const res = spaceFilter ? await client.getFacts({ spaceId: Number(spaceFilter) }) : await client.getFacts();
    setFactsPage(res);
  }, [isPreview, spaceFilter, store]);

  useEffect(() => {
    loadFacts().catch(() => undefined);
  }, [loadFacts]);

  const filteredFacts = useMemo(() => {
    const q = query.trim().toLowerCase();
    return factsPage.facts.filter(
      (f) =>
        f.category !== "people" &&
        (!q || f.title.toLowerCase().includes(q) || f.text.toLowerCase().includes(q) || f.category.toLowerCase().includes(q)),
    );
  }, [factsPage.facts, query]);

  const handleConfirm = async (id: string) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setFactsPage((prev) => ({ ...prev, facts: prev.facts.map((f) => (f.id === id ? { ...f, pending: false } : f)) }));
      return;
    }
    await client.applySettings({ factConfirm: id });
    await loadFacts();
  };

  const handleProfile = async (fact: Fact, next: "pin" | "hide" | null) => {
    const target = fact.profile === next ? null : next;
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setFactsPage((prev) => ({
        ...prev,
        facts: prev.facts.map((f) => (f.id === fact.id ? { ...f, profile: target ?? undefined } : f)),
      }));
      return;
    }
    await client.applySettings({ factProfile: { id: fact.id, profile: target } });
    await loadFacts();
  };

  const handleOpenForget = async (fact: Fact) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setForgetPreview({
        fact,
        pieces: [{ id: 1, source: fact.source, title: fact.title, text: fact.text, place: "Memory Graph" }],
      });
      return;
    }
    const preview = await client.getFactForgetPreview(fact.id);
    setForgetPreview(preview);
  };

  const handleForgetConfirm = async () => {
    if (!forgetPreview) return;
    const id = forgetPreview.fact.id;
    const pieces = forgetPreview.pieces.map((p) => p.id);
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setFactsPage((prev) => ({ ...prev, facts: prev.facts.filter((f) => f.id !== id) }));
      setForgetPreview(null);
      pushToast({ title: "Forgot memory item", tone: "info" });
      return;
    }
    await client.applySettings({ factForget: { id, pieces } });
    setForgetPreview(null);
    await loadFacts();
  };

  const handleSaveNewFact = async () => {
    if (!newTitle.trim() || !newText.trim()) return;
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      const created: Fact = {
        id: `fact-${Date.now()}`,
        category: newCategory.trim() || "preferences",
        title: newTitle.trim(),
        text: newText.trim(),
        source: "Manual entry",
        updated: new Date().toISOString(),
      };
      setFactsPage((prev) => ({ ...prev, facts: [created, ...prev.facts] }));
      setNewFactOpen(false);
      setNewTitle("");
      setNewText("");
      return;
    }
    await client.applySettings({
      factSet: { category: newCategory.trim() || "preferences", title: newTitle.trim(), text: newText.trim() },
    });
    setNewFactOpen(false);
    setNewTitle("");
    setNewText("");
    await loadFacts();
  };

  const handleExport = async () => {
    setExporting(true);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        await bridge.files.saveFile({
          name: "opensecond-memory-export.json",
          text: JSON.stringify(factsPage, null, 2),
          mimeType: "application/json",
          mode: "dialog",
        });
        pushToast({ title: "Saved preview memory export", tone: "success" });
        return;
      }
      const bytes = await client.exportMemory();
      const dataUrl = bytesToBase64DataUrl(bytes, "application/zip");
      await bridge.files.saveFile({
        name: "opensecond-memory-export.zip",
        dataUrl,
        mimeType: "application/zip",
        mode: "dialog",
      });
      pushToast({ title: "Exported memory archive", tone: "success" });
    } catch (err) {
      pushToast({ title: "Export failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-aboutYou">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-chat font-semibold text-[var(--eh-text)]">About You &amp; Memory</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">Facts, working trials, pinned profile items, and full memory export.</p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            size="sm"
            variant="secondary"
            loading={exporting}
            iconLeft={<Icon name="download" className="h-3.5 w-3.5" />}
            onClick={() => {
              handleExport().catch(() => undefined);
            }}
          >
            Export memory
          </Button>
          <Button size="sm" variant="primary" iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={() => setNewFactOpen(true)}>
            Add fact
          </Button>
        </div>
      </div>

      <Card>
        <CardBody className="flex flex-col gap-3 py-3.5">
          <Switch
            checked={nightlyEnabled}
            onCheckedChange={(checked) => {
              const prev = nightlyEnabled;
              setNightlyEnabled(checked);
              saveBoolPref(NIGHTLY_MEMORY_KEY, checked);
              const client = store.getState().getClient();
              if (client && !isPreview) {
                client.applySettings({ memoryNightly: checked }).catch((err) => {
                  setNightlyEnabled(prev);
                  saveBoolPref(NIGHTLY_MEMORY_KEY, prev);
                  pushToast({
                    title: "Could not update nightly distillation",
                    description: err instanceof Error ? err.message : "Error",
                    tone: "danger",
                  });
                });
              }
            }}
            label="Nightly memory distillation"
            description="Synthesize concise preference notes from recent completed conversations each night."
          />
        </CardBody>
      </Card>

      {/* Trial rules */}
      {factsPage.trials && factsPage.trials.length > 0 && (
        <Card>
          <CardBody className="flex flex-col gap-2.5 py-3.5">
            <div className="text-list font-semibold text-[var(--eh-text)]">Trial Rules ({factsPage.trials.length})</div>
            {factsPage.trials.map((trial) => (
              <div
                key={trial.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)] p-2.5"
              >
                <div className="min-w-0 flex-1">
                  <div className="text-list font-medium text-[var(--eh-text)]">{trial.text}</div>
                  <div className="text-caption text-[var(--eh-text-muted)]">From: {trial.said}</div>
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      const client = store.getState().getClient();
                      if (client && connectionMode !== "preview") {
                        client
                          .applySettings({ trialKeep: trial.id })
                          .then(() => loadFacts())
                          .catch(() => undefined);
                      } else {
                        setFactsPage((prev) => ({ ...prev, trials: (prev.trials ?? []).filter((t) => t.id !== trial.id) }));
                      }
                    }}
                  >
                    Keep permanently
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      const client = store.getState().getClient();
                      if (client && connectionMode !== "preview") {
                        client
                          .applySettings({ trialDrop: trial.id })
                          .then(() => loadFacts())
                          .catch(() => undefined);
                      } else {
                        setFactsPage((prev) => ({ ...prev, trials: (prev.trials ?? []).filter((t) => t.id !== trial.id) }));
                      }
                    }}
                  >
                    Drop
                  </Button>
                </div>
              </div>
            ))}
          </CardBody>
        </Card>
      )}

      {/* Searchable facts */}
      <div className="flex flex-wrap items-center gap-2">
        <div className="max-w-[320px] flex-1">
          <Input
            leading={<Icon name="search" className="h-3.5 w-3.5" />}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter facts & preferences..."
          />
        </div>
        {nonAgentSpaces.length > 0 && (
          <div data-testid="about-you-space-filter" className="w-40">
            <Select
              value={spaceFilter}
              onChange={setSpaceFilter}
              options={[
                { value: "", label: "All Spaces" },
                { value: "1", label: "Personal Space" },
                ...nonAgentSpaces.map((s) => ({ value: String(s.id), label: s.name })),
              ]}
            />
          </div>
        )}
        <span className="text-caption text-[var(--eh-text-muted)]">{filteredFacts.length} facts</span>
      </div>

      <div className="flex flex-col gap-2.5">
        {filteredFacts.map((fact) => (
          <Card key={fact.id}>
            <CardBody className="flex flex-col gap-2 py-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span className={`text-list font-semibold text-[var(--eh-text)]${fact.supersededBy ? " line-through opacity-70" : ""}`}>
                    {fact.title}
                  </span>
                  <Badge tone="neutral">{fact.category}</Badge>
                  {fact.pending && <Badge tone="warn">Pending review</Badge>}
                  {fact.profile === "pin" && <Badge tone="accent">Pinned</Badge>}
                  {fact.profile === "hide" && <Badge tone="neutral">Hidden</Badge>}
                  {fact.shared && <Badge tone="neutral">Shared</Badge>}
                  {!fact.shared && fact.scopeId && <Badge tone="neutral">{fact.scopeId}</Badge>}
                  {fact.authority && <Badge tone="neutral">{fact.authority}</Badge>}
                  {fact.groundingStatus && (
                    <Badge tone={fact.groundingStatus === "grounded" ? "success" : "warn"}>{fact.groundingStatus}</Badge>
                  )}
                  {fact.supersededBy && <Badge tone="warn">Superseded by {fact.supersededBy}</Badge>}
                  {fact.retentionHealth && <Badge tone={fact.retentionHealth === "due" ? "warn" : "neutral"}>{fact.retentionHealth}</Badge>}
                  {fact.belowThreshold && <Badge tone="warn">Below floor</Badge>}
                </div>
                <div className="flex items-center gap-1">
                  {fact.pending && (
                    <Button
                      size="sm"
                      variant="primary"
                      iconLeft={<Icon name="check" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        handleConfirm(fact.id).catch(() => undefined);
                      }}
                    >
                      Confirm
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant={fact.profile === "pin" ? "secondary" : "ghost"}
                    iconLeft={<Icon name="pin" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleProfile(fact, "pin").catch(() => undefined);
                    }}
                  >
                    {fact.profile === "pin" ? "Unpin" : "Pin"}
                  </Button>
                  <Button
                    size="sm"
                    variant={fact.profile === "hide" ? "secondary" : "ghost"}
                    iconLeft={<Icon name="eye-off" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleProfile(fact, "hide").catch(() => undefined);
                    }}
                  >
                    {fact.profile === "hide" ? "Unhide" : "Hide"}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleOpenForget(fact).catch(() => undefined);
                    }}
                  >
                    Forget
                  </Button>
                </div>
              </div>
              <p className="text-caption text-[var(--eh-text-muted)]">{fact.text}</p>
            </CardBody>
          </Card>
        ))}
      </div>

      {/* Add fact dialog */}
      <Dialog
        open={newFactOpen}
        onOpenChange={setNewFactOpen}
        title="Add Memory Fact"
        footer={
          <>
            <Button variant="ghost" onClick={() => setNewFactOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={!newTitle.trim() || !newText.trim()}
              onClick={() => {
                handleSaveNewFact().catch(() => undefined);
              }}
            >
              Save fact
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input
            label="Category"
            value={newCategory}
            onChange={(e) => setNewCategory(e.target.value)}
            placeholder="preferences / work / life"
          />
          <Input label="Title" value={newTitle} onChange={(e) => setNewTitle(e.target.value)} placeholder="Short label" />
          <Textarea
            label="Detail"
            value={newText}
            onChange={(e) => setNewText(e.target.value)}
            placeholder="What should your assistant remember?"
          />
        </div>
      </Dialog>

      {/* Forget confirmation dialog */}
      <Dialog
        open={Boolean(forgetPreview)}
        onOpenChange={(open) => {
          if (!open) setForgetPreview(null);
        }}
        title="Forget Fact & Linked Evidence"
        description={forgetPreview ? `Remove "${forgetPreview.fact.title}" and ${forgetPreview.pieces.length} linked memory piece(s)?` : ""}
        footer={
          <>
            <Button variant="ghost" onClick={() => setForgetPreview(null)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                handleForgetConfirm().catch(() => undefined);
              }}
            >
              Forget permanently
            </Button>
          </>
        }
      >
        <div className="text-caption text-[var(--eh-text-muted)]">{forgetPreview?.fact.text}</div>
      </Dialog>
    </div>
  );
}

interface PermissionModeOption {
  value: KnownAgentPermissionMode;
  title: string;
  summary: string;
  detail: string;
  recommended?: boolean;
  defaultMode?: boolean;
}

const AGENT_PERMISSION_OPTIONS: readonly PermissionModeOption[] = [
  {
    value: "full",
    title: "Full Access",
    summary: "Allows WebSearch, WebFetch, Bash, file read/edit, and all OpenSecond MCP tools without prompting.",
    detail: "--permission-mode bypassPermissions",
    recommended: true,
    defaultMode: true,
  },
  {
    value: "web_and_tools",
    title: "Web + OpenSecond tools",
    summary: "Allows WebSearch, WebFetch, and OpenSecond MCP tools while blocking shell commands and local file edits.",
    detail: "--permission-mode dontAsk · WebSearch, WebFetch, mcp__opensecond__*",
  },
  {
    value: "strict",
    title: "Strict (OpenSecond-only)",
    summary: "Allows only OpenSecond MCP tools. Blocks web search, web fetch, shell commands, and local file edits.",
    detail: "--permission-mode dontAsk · mcp__opensecond__*",
  },
];

const DEFAULT_AGENT_PERMISSIONS: AgentPermissions = {
  mode: "full",
  cliPermissionMode: "bypassPermissions",
  allowedTools: [],
  updatedAt: null,
};

function permissionModeLabel(mode: string): string {
  return AGENT_PERMISSION_OPTIONS.find((opt) => opt.value === mode)?.title ?? mode;
}

function previewPermissionsFor(mode: KnownAgentPermissionMode): AgentPermissions {
  if (mode === "web_and_tools") {
    return {
      mode,
      cliPermissionMode: "dontAsk",
      allowedTools: ["WebSearch", "WebFetch"],
      updatedAt: new Date().toISOString(),
    };
  }
  if (mode === "strict") {
    return {
      mode,
      cliPermissionMode: "dontAsk",
      allowedTools: [],
      updatedAt: new Date().toISOString(),
    };
  }
  return {
    mode: "full",
    cliPermissionMode: "bypassPermissions",
    allowedTools: [],
    updatedAt: new Date().toISOString(),
  };
}

/** Card for selecting the server's persisted Claude CLI tool permission mode. */
export function AgentPermissionsCard() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";

  const [permissions, setPermissions] = useState<AgentPermissions>(DEFAULT_AGENT_PERMISSIONS);
  const [loading, setLoading] = useState(!isPreview);
  const [savingMode, setSavingMode] = useState<KnownAgentPermissionMode | null>(null);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    client
      .getAgentPermissions(controller.signal)
      .then((res) => {
        setPermissions(res);
      })
      .catch(() => undefined)
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => {
      controller.abort();
    };
  }, [isPreview, store]);

  const handleSelectMode = async (nextMode: KnownAgentPermissionMode) => {
    if (savingMode || permissions.mode === nextMode) return;
    const prev = permissions;
    const optimistic = { ...prev, ...previewPermissionsFor(nextMode), overrideMode: prev.overrideMode };
    setPermissions(optimistic);

    const client = store.getState().getClient();
    if (!client || isPreview) {
      pushToast({ title: `Agent permissions set to ${permissionModeLabel(nextMode)}`, tone: "success" });
      return;
    }

    setSavingMode(nextMode);
    try {
      const updated = await client.setAgentPermissions({ mode: nextMode });
      setPermissions(updated);
      pushToast({ title: `Agent permissions set to ${permissionModeLabel(updated.mode ?? nextMode)}`, tone: "success" });
    } catch (err) {
      setPermissions(prev);
      pushToast({
        title: "Could not update agent permissions",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setSavingMode(null);
    }
  };

  return (
    <Card data-testid="settings-agent-permissions-card">
      <CardBody className="flex flex-col gap-3.5 py-3.5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2 text-[13.5px] font-semibold text-[var(--eh-text)]">
            <Icon name="shield-check" className="h-4 w-4 text-[var(--eh-text)]" />
            <span>Agent Permissions</span>
            <Badge tone={permissions.overrideMode ? "warn" : "accent"}>
              {permissions.overrideMode
                ? `Server override: ${permissions.overrideMode}`
                : permissionModeLabel(permissions.mode ?? "default")}
            </Badge>
          </div>
          {loading && <span className="text-[11.5px] text-[var(--eh-text-faint)]">Loading...</span>}
        </div>

        <p className="text-[12.5px] text-[var(--eh-text-muted)]">
          Choose which built-in Claude CLI tools run automatically in your rooms and task workers. Configured agents remain isolated in
          strict mode.
        </p>

        {permissions.overrideMode && (
          <div
            data-testid="agent-permissions-override-notice"
            className="rounded-[var(--eh-radius-md)] border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]"
          >
            An explicit server override (<span className="font-mono">{permissions.overrideMode}</span>) is active via{" "}
            <span className="font-mono">--agent-permission-mode</span> or{" "}
            <span className="font-mono">OPENSECOND_AGENT_PERMISSION_MODE</span>. Your saved selection below takes effect once the override
            is removed.
          </div>
        )}

        <div role="radiogroup" aria-label="Agent permission mode" className="flex flex-col gap-2">
          {AGENT_PERMISSION_OPTIONS.map((option) => {
            const selected = permissions.mode === option.value;
            const busy = savingMode === option.value;
            return (
              <ChoiceRow
                key={option.value}
                selected={selected}
                disabled={savingMode !== null}
                testId={`agent-permission-option-${option.value}`}
                onClick={() => {
                  handleSelectMode(option.value).catch(() => undefined);
                }}
                className={savingMode !== null && !busy && "opacity-70"}
              >
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="text-list font-semibold text-[var(--eh-text)]">{option.title}</span>
                  {option.recommended && <Badge tone="accent">Recommended</Badge>}
                  {option.defaultMode && <Badge tone="neutral">Default</Badge>}
                  {busy && <span className="text-caption text-[var(--eh-text-muted)]">Saving...</span>}
                </div>
                <p className="mt-1 text-caption text-[var(--eh-text-muted)]">{option.summary}</p>
                <div className="mt-1 font-mono text-micro text-[var(--eh-text-faint)]">{option.detail}</div>
              </ChoiceRow>
            );
          })}
        </div>
      </CardBody>
    </Card>
  );
}

/** Settings pane: Agent Permissions, Privacy controls, Quiet Hours, Notification test, and archived rooms. */
export function SettingsPrivacyPane() {
  const store = useWorkspaceStoreApi();
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [quiet, setQuiet] = useState<QuietHoursConfig>(() => loadQuietHours());
  const [closeToTray, setCloseToTray] = useState<boolean>(() => loadBoolPref(CLOSE_TO_TRAY_KEY, false));
  const [unarchivingRoomId, setUnarchivingRoomId] = useState<number | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<{ id: number; name: string } | null>(null);
  const [lockSnapshot, setLockSnapshot] = useState<LockSnapshot | null>(null);

  useEffect(() => {
    let active = true;
    bridge.lock
      .getStatus()
      .then((snap) => {
        if (active) setLockSnapshot(snap);
      })
      .catch(() => undefined);
    const unsub = bridge.lock.onChange((next) => {
      if (active) setLockSnapshot(next);
    });
    return () => {
      active = false;
      unsub();
    };
  }, [bridge]);

  const updateLockPrefs = (patch: Partial<{ enabled: boolean; lockOnHide: boolean; idleTimeoutMs: number }>) => {
    bridge.lock
      .updatePrefs(patch)
      .then((next) => setLockSnapshot(next))
      .catch((err) => {
        pushToast({
          title: "Could not update app lock settings",
          description: err instanceof Error ? err.message : "Error",
          tone: "danger",
        });
      });
  };

  const updateQuiet = (next: QuietHoursConfig) => {
    const saved = saveQuietHours(next);
    setQuiet(saved);
  };

  const toggleCloseToTray = (enabled: boolean) => {
    setCloseToTray(enabled);
    saveBoolPref(CLOSE_TO_TRAY_KEY, enabled);
    bridge.window.setCloseToTray(enabled).catch(() => undefined);
  };

  const inactiveRooms = useMemo(() => (state?.rooms ?? []).filter((r) => !r.active), [state?.rooms]);
  const mainRoomId = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;

  const handleUnarchiveRoom = async (roomId: number, projectId?: number | null) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      store.setState((prev) =>
        prev.state
          ? {
              state: {
                ...prev.state,
                rooms: (prev.state.rooms ?? []).map((r) => (r.id === roomId ? { ...r, active: true, status: "active" } : r)),
              },
            }
          : prev,
      );
      pushToast({ title: "Channel restored to active workspace", tone: "success" });
      return;
    }
    setUnarchivingRoomId(roomId);
    try {
      await client.applySettings(projectId ? { projectSet: { id: projectId, status: "active" } } : { room: roomId, on: true });
      await store.getState().refreshRoomState();
      pushToast({ title: "Channel unarchived", tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not restore channel", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setUnarchivingRoomId(null);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-privacy">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Privacy &amp; Notifications</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">
          What stays on this computer, built-in AI, agent tool permissions, app lock, quiet hours schedule, desktop notification tests, and
          archived rooms.
        </p>
      </div>

      <LocalOnlyCard />

      <BuiltinAiCard />

      {/* Agent tool permissions */}
      <AgentPermissionsCard />

      {/* App Lock & Touch ID */}
      <Card data-testid="settings-app-lock-card">
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="lock" className="h-4 w-4 text-[var(--eh-text)]" />
              <span>App Lock &amp; Touch ID</span>
              <Badge tone={lockSnapshot?.biometricAvailable ? "success" : "neutral"}>
                {lockSnapshot?.biometricAvailable
                  ? "Touch ID ready"
                  : lockSnapshot?.platformSupportsTouchId
                    ? "Device password / cover"
                    : "Privacy cover"}
              </Badge>
            </div>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                bridge.lock.lockNow().catch(() => undefined);
              }}
            >
              Lock now
            </Button>
          </div>

          <Switch
            checked={lockSnapshot?.enabled ?? false}
            onCheckedChange={(enabled) => updateLockPrefs({ enabled })}
            label="Require unlock at launch and after inactivity"
            description="Covers workspace contents at launch, when sleeping, or after the idle timeout."
          />

          <Switch
            checked={lockSnapshot?.lockOnHide ?? true}
            disabled={!lockSnapshot?.enabled}
            onCheckedChange={(lockOnHide) => updateLockPrefs({ lockOnHide })}
            label="Obscure workspace while hidden or minimized"
            description="Blanks window contents from task switchers whenever all windows are hidden."
          />

          <div className="max-w-[260px]">
            <Select
              label="Auto-lock idle timeout"
              disabled={!lockSnapshot?.enabled}
              value={String(lockSnapshot?.idleTimeoutMs ?? 300_000)}
              onChange={(val) => updateLockPrefs({ idleTimeoutMs: Number(val) })}
              options={[
                { value: "60000", label: "1 minute" },
                { value: "300000", label: "5 minutes" },
                { value: "900000", label: "15 minutes" },
                { value: "1800000", label: "30 minutes" },
              ]}
            />
          </div>
        </CardBody>
      </Card>

      {/* Quiet hours & Notification test */}
      <div id="settings-notifications" className="scroll-mt-4" />
      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="bell" className="h-4 w-4 text-[var(--eh-text)]" />
              <span>Desktop Notifications &amp; Quiet Hours</span>
            </div>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                bridge.shell.notify({ title: "OpenSecond", body: "Desktop notifications are active." }).catch(() => undefined);
                pushToast({ title: "Dispatched sample desktop notification", tone: "info" });
              }}
            >
              Send test notification
            </Button>
          </div>

          <Switch
            checked={quiet.enabled}
            onCheckedChange={(enabled) => updateQuiet({ ...quiet, enabled })}
            label="Enable quiet hours"
            description="Suppress non-urgent check-ins and routine sounds overnight."
          />

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Input
              label="Quiet start (24h)"
              value={quiet.start}
              disabled={!quiet.enabled}
              onChange={(e) => updateQuiet({ ...quiet, start: e.target.value })}
            />
            <Input
              label="Quiet end (24h)"
              value={quiet.end}
              disabled={!quiet.enabled}
              onChange={(e) => updateQuiet({ ...quiet, end: e.target.value })}
            />
          </div>

          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <Switch
              checked={closeToTray}
              onCheckedChange={toggleCloseToTray}
              label="Keep window in system tray when closed"
              description="Closing the main window hides OpenSecond to the menu bar or system tray while notifications stay active."
            />
          </div>
        </CardBody>
      </Card>

      {/* Per-room notification preferences overview */}
      <RoomNotificationsOverviewCard />

      {/* Inactive/paused rooms */}
      <Card>
        <CardBody className="flex flex-col gap-2 py-3.5">
          <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
            <Icon name="lock" className="h-4 w-4 text-[var(--eh-text-muted)]" />
            <span>Inactive &amp; Archived Channels ({inactiveRooms.length})</span>
          </div>
          {inactiveRooms.length === 0 ? (
            <div className="text-caption text-[var(--eh-text-muted)]">All channels are currently active.</div>
          ) : (
            inactiveRooms.map((r) => {
              const linkedPid = r.project ?? null;
              const deletable = canDeleteChannel(r, { mainId: mainRoomId, agents: state?.agents });
              return (
                <div key={r.id} className="flex items-center justify-between gap-2 py-1 text-caption">
                  <div className="flex items-center gap-2">
                    <span className="text-[var(--eh-text)]">{r.name}</span>
                    <Badge tone="neutral">{r.status ?? "inactive"}</Badge>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="sm"
                      variant="secondary"
                      loading={unarchivingRoomId === r.id}
                      onClick={() => {
                        handleUnarchiveRoom(r.id, linkedPid).catch(() => undefined);
                      }}
                    >
                      Unarchive
                    </Button>
                    {deletable && (
                      <Button
                        size="sm"
                        variant="danger-outline"
                        data-testid={`delete-archived-room-${r.id}`}
                        onClick={() => setDeleteTarget({ id: r.id, name: r.name })}
                      >
                        Delete
                      </Button>
                    )}
                  </div>
                </div>
              );
            })
          )}
        </CardBody>
      </Card>
      <DeleteChannelDialog
        open={deleteTarget !== null}
        onOpenChange={(next) => {
          if (!next) setDeleteTarget(null);
        }}
        room={deleteTarget}
      />
    </div>
  );
}

/** Settings pane: Sharing preview & waitlist opt-in. */
export function SettingsSharingPane() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const [joined, setJoined] = useState(false);

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-sharing">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Sharing &amp; Collaboration</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">End-to-end encrypted channel and project sharing for companion devices.</p>
      </div>

      <Card>
        <CardBody className="flex flex-col gap-3 py-4">
          <div className="flex items-center gap-2">
            <Icon name="sparkles" className="h-4 w-4 text-[var(--eh-text)]" />
            <span className="text-body font-semibold text-[var(--eh-text)]">Shared Channels across devices (Early Preview)</span>
            <Badge tone="accent">Invite-only</Badge>
          </div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Collaborate selectively on specific project rooms while keeping personal notes, memory facts, and credentials local to your own
            Home.
          </p>
          <div>
            <Button
              size="sm"
              variant={joined ? "secondary" : "primary"}
              disabled={joined}
              onClick={() => {
                const client = store.getState().getClient();
                if (!client || connectionMode === "preview") {
                  setJoined(true);
                  pushToast({ title: "Added to sharing early access list", tone: "success" });
                  return;
                }
                client
                  .joinWaitlist("sharing")
                  .then(() => {
                    setJoined(true);
                    pushToast({ title: "Added to sharing early access list", tone: "success" });
                  })
                  .catch((err) => {
                    pushToast({
                      title: "Could not join sharing early access",
                      description: err instanceof Error ? err.message : "Request failed",
                      tone: "danger",
                    });
                  });
              }}
            >
              {joined ? "On early access list" : "Request early access"}
            </Button>
          </div>
        </CardBody>
      </Card>
    </div>
  );
}

interface ShortcutItem {
  combo: string;
  action: string;
  category: string;
}

function formatPerfMs(ms: number): string {
  if (!Number.isFinite(ms)) return "0 ms";
  return `${Math.round(ms * 10) / 10} ms`;
}

/** Settings pane: Searchable OS-aware Keyboard Shortcuts reference, Diagnostics loop report, and Connect switcher. */
export function SettingsAdvancedPane({ isMac }: { isMac: boolean }) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const developerMode = useWorkspace((s) => s.developerMode);

  const [filter, setFilter] = useState("");
  const [loop, setLoop] = useState<LoopReport | null>(null);
  const [loadingLoop, setLoadingLoop] = useState(false);
  const [perfSnap, setPerfSnap] = useState(() => getDesktopPerfSnapshot());

  const perfSummaryEntries = useMemo(
    () => Object.entries(perfSnap.summaryByKind).sort(([a], [b]) => a.localeCompare(b)),
    [perfSnap.summaryByKind],
  );
  const perfCounterEntries = useMemo(() => Object.entries(perfSnap.counters).sort(([a], [b]) => a.localeCompare(b)), [perfSnap.counters]);

  const refreshPerf = () => {
    setPerfSnap(getDesktopPerfSnapshot());
  };

  const clearPerf = () => {
    desktopPerf.clear();
    setPerfSnap(getDesktopPerfSnapshot());
  };

  const mod = isMac ? "⌘" : "Ctrl";
  const shortcuts: readonly ShortcutItem[] = useMemo(
    () => [
      { category: "Navigation", combo: `${mod}K`, action: "Open Spotlight command palette" },
      { category: "Navigation", combo: isMac ? "⌘\\" : "Ctrl+\\", action: "Toggle sidebar" },
      { category: "Navigation", combo: `${mod}[`, action: "Go back in navigation history" },
      { category: "Navigation", combo: `${mod},`, action: "Open Settings" },
      { category: "Navigation", combo: `${mod}0 .. ${mod}9`, action: "Quick-switch channels" },
      { category: "Quick Capture", combo: `${mod}+Shift+N`, action: "Open Quick Note overlay" },
      { category: "Quick Capture", combo: `${mod}+Shift+D`, action: "Open Daily Notes / Diary" },
      { category: "Views", combo: `${mod}+Shift+Y`, action: "Open Calendar & Deadlines" },
      { category: "Views", combo: `${mod}+Shift+T`, action: "Open Tasks" },
      { category: "Chat & Panels", combo: `${mod}.`, action: "Toggle Runtime (Model/Machine/Account) popover" },
      { category: "Chat & Panels", combo: `${mod}+Shift+Enter`, action: "Expand or restore HTML Report pane" },
      { category: "Chat & Panels", combo: `${mod}+Shift+L`, action: "Lock OpenSecond" },
      { category: "Chat & Panels", combo: "Esc", action: "Dismiss overlay, File Viewer, Quick Note, or Report" },
    ],
    [isMac, mod],
  );

  const filteredShortcuts = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return q
      ? shortcuts.filter(
          (s) => s.action.toLowerCase().includes(q) || s.combo.toLowerCase().includes(q) || s.category.toLowerCase().includes(q),
        )
      : shortcuts;
  }, [filter, shortcuts]);

  const runLoopCheck = async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setLoop({
        lag: { ms: 3, p95_1m: 3, max_1m: 4, p95_5m: 3, max_5m: 4 },
        slow: [{ what: "render:room-list", n: 1, ms: 4, max: 4 }],
      });
      return;
    }
    setLoadingLoop(true);
    try {
      const report = await client.getLoopReport();
      setLoop(report);
    } finally {
      setLoadingLoop(false);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-advanced">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Keyboard Shortcuts &amp; Diagnostics</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">
          Complete desktop keymap plus server event-loop and connection diagnostics.
        </p>
      </div>

      {/* Developer Mode */}
      <Card>
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
            <Icon name="activity" className="h-4 w-4 text-[var(--eh-text-muted)]" />
            <span>Developer Mode</span>
          </div>
          <div data-testid="settings-developer-mode">
            <Switch
              checked={developerMode}
              onCheckedChange={(checked) => store.getState().setDeveloperMode(checked)}
              label="Show the Lab"
              description="Adds the Lab to the sidebar: the numbers behind each Focus, Perceive and Beliefs decision, a scoreboard, one-click labels and a 7-day replay. Also shows a Math receipt in message traces."
            />
          </div>
        </CardBody>
      </Card>

      {/* Shortcuts */}
      <Card>
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="keyboard" className="h-4 w-4 text-[var(--eh-text)]" />
              <span>Keyboard Shortcuts ({filteredShortcuts.length})</span>
            </div>
            <div className="w-[230px]">
              <Input
                leading={<Icon name="search" className="h-3.5 w-3.5" />}
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder="Search shortcuts..."
              />
            </div>
          </div>

          <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
            {filteredShortcuts.map((item) => (
              <div key={`${item.combo}-${item.action}`} className="flex items-center justify-between gap-3 py-2 first:pt-1 last:pb-1">
                <div className="flex items-center gap-2">
                  <Badge tone="neutral">{item.category}</Badge>
                  <span className="text-caption text-[var(--eh-text)]">{item.action}</span>
                </div>
                <kbd className="rounded border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2 py-0.5 font-mono text-caption text-[var(--eh-text)]">
                  {item.combo}
                </kbd>
              </div>
            ))}
          </div>
        </CardBody>
      </Card>

      {/* Diagnostics + Switch server */}
      <Card>
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="activity" className="h-4 w-4 text-[var(--eh-info)]" />
              <span>Server Diagnostics &amp; Workplaces</span>
            </div>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                loading={loadingLoop}
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  runLoopCheck().catch(() => undefined);
                }}
              >
                Measure loop lag
              </Button>
              <Button size="sm" variant="ghost" onClick={() => store.getState().navigate({ kind: "connect" })}>
                Switch Home / Workspace
              </Button>
            </div>
          </div>

          {loop && (
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-caption">
              <div className="font-medium text-[var(--eh-text)]">Event-loop lag: {loop.lag.ms} ms</div>
              {loop.slow.length > 0 && (
                <div className="mt-1 text-[var(--eh-text-muted)]">
                  Slow ticks: {loop.slow.map((s) => `${s.what} (${s.ms} ms)`).join(", ")}
                </div>
              )}
            </div>
          )}
        </CardBody>
      </Card>

      {/* Client Performance */}
      <Card data-testid="settings-client-perf-card">
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="activity" className="h-4 w-4 text-[var(--eh-text-muted)]" />
              <span>Client Performance</span>
              <Badge tone="neutral" data-testid="client-perf-capacity">
                {perfSnap.spans.length} / {perfSnap.capacity} spans
              </Badge>
            </div>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                data-testid="client-perf-refresh"
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={refreshPerf}
              >
                Refresh
              </Button>
              <Button size="sm" variant="ghost" data-testid="client-perf-clear" onClick={clearPerf}>
                Clear
              </Button>
            </div>
          </div>

          {perfSummaryEntries.length === 0 ? (
            <div className="text-caption text-[var(--eh-text-muted)]" data-testid="client-perf-empty">
              No client spans recorded yet.
            </div>
          ) : (
            <div className="overflow-x-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
              <table className="w-full border-collapse text-left text-caption tabular-nums" data-testid="client-perf-summary-table">
                <thead>
                  <tr className="border-b border-[var(--eh-border-subtle)] text-micro text-[var(--eh-text-faint)]">
                    <th className="px-3 py-1.5 font-medium">Span</th>
                    <th className="px-3 py-1.5 text-right font-medium">Count</th>
                    <th className="px-3 py-1.5 text-right font-medium">p50</th>
                    <th className="px-3 py-1.5 text-right font-medium">p95</th>
                    <th className="px-3 py-1.5 text-right font-medium">Max</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--eh-border-subtle)]">
                  {perfSummaryEntries.map(([name, metric]) => (
                    <tr key={name} data-testid={`client-perf-row-${name}`}>
                      <td className="px-3 py-1.5 font-mono text-[var(--eh-text)]">{name}</td>
                      <td className="px-3 py-1.5 text-right text-[var(--eh-text-muted)]">{metric.count}</td>
                      <td className="px-3 py-1.5 text-right text-[var(--eh-text-muted)]">{formatPerfMs(metric.p50Ms)}</td>
                      <td className="px-3 py-1.5 text-right text-[var(--eh-text-muted)]">{formatPerfMs(metric.p95Ms)}</td>
                      <td className="px-3 py-1.5 text-right text-[var(--eh-text-muted)]">{formatPerfMs(metric.maxMs)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          {perfCounterEntries.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5" data-testid="client-perf-counters">
              <span className="text-micro font-medium text-[var(--eh-text-faint)]">Counters:</span>
              {perfCounterEntries.map(([name, value]) => (
                <Badge key={name} tone="neutral" data-testid={`client-perf-counter-${name}`}>
                  <span className="font-mono">{name}</span>: {value}
                </Badge>
              ))}
            </div>
          )}
        </CardBody>
      </Card>
    </div>
  );
}

/** Settings pane: Desktop release channel, cryptographic update verification, download, and install. */
export function SettingsUpdatesPane() {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();
  const [status, setStatus] = useState<UpdaterStatus | null>(null);
  const [checking, setChecking] = useState(false);

  useEffect(() => {
    bridge.updater
      .getStatus()
      .then(setStatus)
      .catch(() => undefined);
    return bridge.updater.onStatus(setStatus);
  }, [bridge]);

  const handleChannelChange = async (channel: UpdaterStatus["channel"]) => {
    try {
      const next = await bridge.updater.setChannel(channel);
      setStatus(next);
      pushToast({ title: `Release channel switched to ${channel}`, tone: "info" });
    } catch (err) {
      pushToast({ title: "Could not switch channel", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const handleCheckNow = async () => {
    setChecking(true);
    try {
      const next = await bridge.updater.checkNow();
      setStatus(next);
      if (next.error) {
        pushToast({ title: "Update check issue", description: next.error, tone: "warn" });
      } else if (!next.supported && next.unsupportedReason) {
        pushToast({ title: "Automatic updates disabled", description: next.unsupportedReason, tone: "info" });
      } else {
        pushToast({
          title: next.availableVersion ? `Update ${next.availableVersion} available` : "You are on the latest version",
          tone: next.availableVersion ? "info" : "success",
        });
      }
    } finally {
      setChecking(false);
    }
  };

  const handleDownload = async () => {
    try {
      const next = await bridge.updater.download();
      setStatus(next);
      if (next.staged) {
        pushToast({ title: `Update ${next.availableVersion ?? ""} verified & ready`, tone: "success" });
      }
    } catch (err) {
      pushToast({ title: "Download failed", description: err instanceof Error ? err.message : "Verification error", tone: "danger" });
    }
  };

  const handleInstall = async () => {
    try {
      await bridge.updater.install();
    } catch (err) {
      pushToast({ title: "Install failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const downloadPct =
    typeof status?.downloadProgress === "number" ? Math.max(0, Math.min(100, Math.round(status.downloadProgress * 100))) : 0;

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-updates">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Updates &amp; Release Channel</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">
          Signed Alpha, Beta, and Stable release channels verified with SHA-256 and Minisign Ed25519.
        </p>
      </div>

      <Card>
        <CardBody className="flex flex-col gap-4 py-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">
                Current version: <span className="font-mono">{status?.currentVersion ?? "0.1.0"}</span>
                {status && status.currentBuild > 0 && (
                  <span className="ml-2 text-caption font-normal text-[var(--eh-text-faint)]">build {status.currentBuild}</span>
                )}
              </div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                {status?.staged
                  ? `Update ${status.availableVersion} staged and cryptographically verified.`
                  : status?.availableVersion
                    ? `Available: ${status.availableVersion}${status.availableBuild ? ` (build ${status.availableBuild})` : ""}`
                    : status?.lastChecked
                      ? `Last checked ${new Date(status.lastChecked).toLocaleString()}`
                      : "No pending updates downloaded."}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {status?.availableVersion && !status.staged && (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={Boolean(status.downloading)}
                  iconLeft={<Icon name="download" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleDownload().catch(() => undefined);
                  }}
                >
                  {status.downloading ? `Downloading (${downloadPct}%)` : "Download update"}
                </Button>
              )}
              {status?.staged && (
                <Button
                  size="sm"
                  variant="primary"
                  iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleInstall().catch(() => undefined);
                  }}
                >
                  Install &amp; restart
                </Button>
              )}
              <Button
                size="sm"
                variant={status?.availableVersion ? "ghost" : "primary"}
                loading={checking || Boolean(status?.checking)}
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleCheckNow().catch(() => undefined);
                }}
              >
                Check for updates
              </Button>
            </div>
          </div>

          {status?.downloading && <ProgressBar value={downloadPct} showValue label={`Downloading update (${downloadPct}%)`} />}

          {status?.notes && (
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-caption whitespace-pre-wrap text-[var(--eh-text)]">
              {status.notes}
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Release channel</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Alpha includes newest improvements immediately.</div>
            </div>
            <SegmentedControl
              aria-label="Release channel"
              value={status?.channel ?? "alpha"}
              onChange={(val) => {
                handleChannelChange(val).catch(() => undefined);
              }}
              options={[
                { value: "alpha", label: "Alpha" },
                { value: "beta", label: "Beta" },
                { value: "stable", label: "Stable" },
              ]}
            />
          </div>

          {status && !status.supported && status.unsupportedReason && (
            <div className="text-caption text-[var(--eh-text-faint)]">{status.unsupportedReason}</div>
          )}
          {status?.error && <div className="text-caption text-[var(--eh-danger-text)]">{status.error}</div>}
        </CardBody>
      </Card>
    </div>
  );
}
