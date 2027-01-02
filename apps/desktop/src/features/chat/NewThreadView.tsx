import { useEffect, useMemo, useRef, useState, type ChangeEvent, type KeyboardEvent } from "react";
import { EFFORT_LEVELS, evaluateDeviceFollowsModel, type EffortLevel, type NewThreadDraftPrefs } from "@opensecond/client-sync/modelPicker";
import type { ChatFile, CreateThreadRequest, DriverKindDto, ProviderInstance, ProvidersPage } from "@/api/types.ts";
import { DropdownMenu, Icon, cn, useToast, type MenuEntry } from "@/design-system/index.ts";
import { ASK_SUGGESTIONS } from "@/features/chat/agent/AskHome.tsx";
import AskHomeTargetPills, { readDraftPrefs, writeDraftPrefs } from "@/features/chat/agent/AskHomeTargetPills.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface NewThreadViewProps {
  spaceId?: number;
  agentId?: string;
  isMac: boolean;
}

interface DraftModelSelection {
  instanceId: string;
  driver: DriverKindDto;
  device: string;
  model: string;
  modelLabel: string;
  effort?: EffortLevel;
}

const TRAY_BTN =
  "inline-flex h-[36px] max-w-[260px] items-center gap-[8px] rounded-[var(--eh-radius-md)] px-[10px] text-body whitespace-nowrap text-[var(--eh-text-muted)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]";

function deriveThreadTitle(prompt: string): string {
  const first = prompt
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find(Boolean);
  return first ? (first.length > 60 ? first.slice(0, 60).trimEnd() : first) : "New thread";
}

function toDriverKind(d: string): DriverKindDto {
  return d === "claude" || d === "acp" || d === "codex" || d === "opencode" || d === "http" ? d : "claude";
}

/** Lazy-loaded full New Thread screen that creates a thread and sends its opening message in one `POST /api/threads` call. */
export function NewThreadView({ spaceId, agentId, isMac }: NewThreadViewProps) {
  const store = useWorkspaceStoreApi();
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const agents = useWorkspace((s) => s.state?.agents);
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();

  const [text, setText] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [files, setFiles] = useState<ChatFile[]>([]);
  const [prefs, setPrefs] = useState<NewThreadDraftPrefs>(readDraftPrefs);
  const [providers, setProviders] = useState<ProvidersPage | null>(null);
  const [draftModel, setDraftModel] = useState<DraftModelSelection | null>(null);
  const [draftEffort, setDraftEffort] = useState<EffortLevel | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const heading = agentId ? `New thread with ${agents?.find((a) => a.id === agentId)?.name ?? agentId}` : "What should we work on?";

  useEffect(() => {
    textareaRef.current?.focus();
    store
      .getState()
      .loadRuntimeDetails?.(activeRoom || 1)
      .catch(() => undefined);
  }, [activeRoom, agentId, spaceId, store]);

  useEffect(() => {
    if (!client?.getProviders) return;
    let alive = true;
    client
      .getProviders()
      .then((p) => alive && p?.instances && setProviders(p))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [client]);

  const availableInstances = useMemo(
    () => (providers?.instances ?? []).filter((i) => i.enabled && i.available !== false && (i.models?.length ?? 0) > 0),
    [providers?.instances],
  );
  const updatePrefs = (next: NewThreadDraftPrefs) => {
    writeDraftPrefs(next);
    setPrefs(next);
  };

  const modelMenuItems = useMemo<MenuEntry[]>(() => {
    const pickModel = (inst: ProviderInstance, modelId: string, modelLabel: string) => {
      const device = inst.device || "server";
      setDraftModel({ instanceId: inst.id, driver: toDriverKind(inst.driver), device, model: modelId, modelLabel });
      const outcome = evaluateDeviceFollowsModel(prefs.deviceId ?? "server", device, false);
      if (outcome.action === "switch_silent") {
        setPrefs((prev) => {
          const next = { ...prev, deviceId: outcome.nextDevice === "server" ? null : outcome.nextDevice };
          writeDraftPrefs(next);
          return next;
        });
      }
    };
    const items: MenuEntry[] = [
      {
        id: "model-default",
        label: "Default model",
        icon: <Icon name={!draftModel ? "check" : "sparkles"} className="h-3.5 w-3.5" />,
        onSelect: () => {
          setDraftModel(null);
          setDraftEffort(null);
        },
      },
    ];
    if (availableInstances.length > 0) {
      items.push({ kind: "separator", id: "sep-models" });
      for (const inst of availableInstances) {
        const dev = inst.device && inst.device !== "server" ? inst.device : "Cloud";
        for (const m of inst.models ?? []) {
          const label = m.shortName || m.name;
          items.push({
            id: `${inst.device}/${inst.id}/${m.id}`,
            label: `${label} · ${inst.label} (${dev})`,
            icon: <Icon name={draftModel?.instanceId === inst.id && draftModel.model === m.id ? "check" : "cpu"} className="h-3.5 w-3.5" />,
            onSelect: () => pickModel(inst, m.id, label),
          });
        }
      }
    }
    items.push({ kind: "separator", id: "sep-effort" });
    for (const eff of EFFORT_LEVELS) {
      const on = draftEffort === eff.id;
      items.push({
        id: `effort-${eff.id}`,
        label: `Effort: ${eff.label}`,
        icon: <Icon name={on ? "check" : "sliders"} className="h-3.5 w-3.5" />,
        onSelect: () => setDraftEffort(on ? null : eff.id),
      });
    }
    return items;
  }, [availableInstances, draftEffort, draftModel, prefs.deviceId]);

  const effortSpec = draftEffort ? EFFORT_LEVELS.find((e) => e.id === draftEffort) : undefined;
  const baseModelLabel = draftModel?.modelLabel ?? "Default model";
  const modelPillLabel = effortSpec ? `${baseModelLabel} · ${effortSpec.shortLabel}` : baseModelLabel;

  const fail = (title: string, err?: unknown) =>
    pushToast({ title, description: err instanceof Error ? err.message : undefined, tone: "danger" });

  const handleFileSelect = async (e: ChangeEvent<HTMLInputElement>) => {
    const picked = Array.from(e.target.files ?? []);
    e.target.value = "";
    if (!picked.length) return;
    if (!client?.uploadFile) {
      pushToast({ title: "Uploads unavailable", tone: "warn" });
      return;
    }
    setUploading(true);
    try {
      const out = await Promise.all(picked.map((f) => client.uploadFile(f, f.name, f.type || "application/octet-stream")));
      setFiles((prev) => [...prev, ...out]);
    } catch (err) {
      fail("Could not upload file", err);
    } finally {
      setUploading(false);
    }
  };

  const handleSend = async () => {
    const trimmed = text.trim();
    if (!trimmed || submitting) return;
    if (!client?.createThread) {
      fail("Cannot start thread");
      return;
    }
    const sentText = text;
    const device = prefs.deviceId?.trim() || null;
    const overrideDevice = device ?? draftModel?.device ?? null;
    const req: CreateThreadRequest = {
      title: deriveThreadTitle(trimmed),
      initialMessage: trimmed,
      spaceId: spaceId ?? activeSpaceId ?? 1,
      ...(agentId ? { agentId } : {}),
      ...(files.length ? { files } : {}),
      ...(overrideDevice ? { device: overrideDevice } : {}),
      ...(device ? { target: { machine: device, cwd: prefs.projectPath?.trim() || ".", worktree: prefs.worktree } } : {}),
      ...(draftModel ? { instanceId: draftModel.instanceId, driver: draftModel.driver, model: draftModel.model } : {}),
      ...(draftEffort ? { effort: draftEffort } : {}),
    };
    setSubmitting(true);
    try {
      const created = await client.createThread(req);
      setText("");
      setFiles([]);
      const projectName = prefs.projectPath?.trim().split(/[\\/]/).filter(Boolean).pop();
      const newRow = {
        id: created.id,
        name: created.title || req.title,
        unread: 0,
        needs: 0,
        busy: true,
        active: true,
        space: created.spaceId ?? req.spaceId ?? 1,
        kind: "bounded" as const,
        ...(agentId ? { assignedAgentId: agentId } : {}),
        ...(draftModel ? { providerDriver: draftModel.driver } : {}),
        deviceName: device ?? "Cloud",
        deviceIsCloud: !device || device === "server",
        ...(projectName ? { projectName } : {}),
        lastAt: new Date().toISOString(),
        last: trimmed,
      };
      store.setState((prev) => {
        if (!prev.state) return prev;
        const cur = prev.state.rooms ?? [];
        const roomsNext = cur.some((r) => r.id === created.id)
          ? cur.map((r) => (r.id === created.id ? { ...r, ...newRow } : r))
          : [...cur, newRow];
        return { ...prev, state: { ...prev.state, rooms: roomsNext } };
      });
      await store
        .getState()
        .refreshRoomState(created.id)
        .catch(() => undefined);
      store.getState().selectRoom(created.id);
    } catch (err) {
      setText(sentText);
      fail("Could not create thread", err);
    } finally {
      setSubmitting(false);
    }
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      handleSend().catch(() => undefined);
    }
  };

  const prefill = (prompt: string) => {
    setText(prompt);
    textareaRef.current?.focus();
  };

  return (
    <div data-testid="new-thread-view" className="flex min-h-0 flex-1 flex-col bg-[var(--eh-bg)]">
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[calc(var(--container-column)+32px)] flex-col px-[16px] pt-[max(24px,calc(32svh-72px))] pb-[48px]">
          <h1 data-testid="new-thread-heading" className="mb-[8px] text-center text-page-title font-normal text-[var(--eh-text)]">
            {heading}
          </h1>
          <p className="mb-[28px] text-center text-body text-[var(--eh-text-muted)]">Pick a project and device, or just start typing.</p>

          <div
            data-testid="new-thread-composer"
            data-composer-variant="stacked"
            className="relative z-10 flex flex-col rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-[12px] shadow-[var(--eh-shadow-composer)]"
          >
            <textarea
              ref={textareaRef}
              data-testid="new-thread-input"
              aria-label="New thread message"
              rows={3}
              value={text}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={handleKeyDown}
              placeholder="Work on anything"
              className="w-full resize-none bg-transparent px-[4px] py-[2px] text-chat text-[var(--eh-text)] placeholder:text-[var(--eh-text-faint)] focus:outline-none"
            />

            {files.length > 0 && (
              <div data-testid="new-thread-files" className="mt-[8px] flex flex-wrap gap-1.5">
                {files.map((f, idx) => (
                  <span
                    key={`${f.url}-${idx}`}
                    className="inline-flex items-center gap-1.5 rounded-full bg-[var(--eh-control-fill)] px-2.5 py-1 text-caption text-[var(--eh-text)]"
                  >
                    <Icon name="paperclip" className="h-3 w-3 text-[var(--eh-text-muted)]" />
                    <span className="max-w-[180px] truncate">{f.name}</span>
                    <button
                      type="button"
                      aria-label={`Remove ${f.name}`}
                      onClick={() => setFiles((prev) => prev.filter((_, i) => i !== idx))}
                      className="rounded-full text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                    >
                      <Icon name="x" className="h-3 w-3" />
                    </button>
                  </span>
                ))}
              </div>
            )}

            <div className="mt-[10px] flex items-center justify-between gap-2">
              <div className="flex items-center gap-1">
                <input
                  ref={fileInputRef}
                  type="file"
                  multiple
                  hidden
                  onChange={(e) => {
                    handleFileSelect(e).catch(() => undefined);
                  }}
                />
                <button
                  type="button"
                  data-testid="new-thread-attach"
                  aria-label="Attach files"
                  disabled={uploading || submitting}
                  onClick={() => fileInputRef.current?.click()}
                  className="inline-flex h-[32px] w-[32px] items-center justify-center rounded-full text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)] disabled:opacity-50"
                >
                  <Icon name={uploading ? "loader" : "paperclip"} className={cn("h-4 w-4", uploading && "animate-spin")} />
                </button>
                <span className="text-caption text-[var(--eh-text-faint)]">
                  {isMac ? "Enter to send · ⇧Enter newline" : "Enter to send · Shift+Enter newline"}
                </span>
              </div>

              <button
                type="button"
                data-testid="new-thread-send"
                aria-label="Send message and start thread"
                disabled={!text.trim() || submitting}
                onClick={() => {
                  handleSend().catch(() => undefined);
                }}
                className="inline-flex h-[34px] w-[34px] items-center justify-center rounded-full bg-[var(--eh-cta)] text-[var(--eh-cta-text)] transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-40"
              >
                <Icon name={submitting ? "loader" : "arrow-up"} className={cn("h-4 w-4", submitting && "animate-spin")} />
              </button>
            </div>
          </div>

          <div
            data-testid="new-thread-tray"
            className="relative z-0 mx-[20px] -mt-[20px] overflow-clip rounded-b-[var(--eh-radius-card)] bg-[var(--eh-surface-raised)] pt-[20px]"
          >
            <AskHomeTargetPills
              rooms={rooms}
              buttonClass={TRAY_BTN}
              prefs={prefs}
              onChange={updatePrefs}
              trailing={
                <DropdownMenu
                  aria-label="Choose draft model and effort"
                  items={modelMenuItems}
                  trigger={({ toggle, ...aria }) => (
                    <button type="button" data-testid="new-thread-model-pill" onClick={toggle} className={`${TRAY_BTN} ml-auto`} {...aria}>
                      <Icon name="cpu" className="h-3.5 w-3.5" />
                      <span className="truncate">{modelPillLabel}</span>
                      <Icon name="chevron-down" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" />
                    </button>
                  )}
                />
              }
            />
          </div>

          <div role="list" aria-label="Suggestions" className="mt-[28px] flex w-full flex-col">
            {ASK_SUGGESTIONS.map((s, i) => (
              <div role="listitem" key={s.id}>
                <button
                  type="button"
                  data-testid={`new-thread-suggestion-${s.id}`}
                  onClick={() => prefill(s.text)}
                  style={{ animationDelay: `${i * 0.06}s` }}
                  className="eh-rise-in flex min-h-[52px] w-full items-center gap-[12px] rounded-[var(--eh-radius-md)] py-[12px] pr-[8px] pl-[14px] text-left text-chat text-[var(--eh-text)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)]"
                >
                  <Icon name={s.icon} className="h-[24px] w-[24px] text-[var(--eh-text-faint)]" />
                  <span className="min-w-0 flex-1">{s.text}</span>
                </button>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
