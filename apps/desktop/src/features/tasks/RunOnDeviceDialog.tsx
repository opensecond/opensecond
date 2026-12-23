import { useEffect, useMemo, useState } from "react";
import type { Branches, ComputePreviewResponse, Effort, FolderEntry } from "@/api/types.ts";
import {
  Badge,
  Button,
  Dialog,
  DialogBody,
  Input,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { PREVIEW_BRANCHES, PREVIEW_FOLDERS, PREVIEW_FOLDER_LISTING, fireAndForget, usePhase3Client } from "@/features/phase3Data.ts";
import { loadPicker, usePicker } from "@/features/providers/pickerStore.ts";
import { findModel, modelChoices, reasoningOf } from "@/features/providers/providerModel.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";

const EMPTY_BRANCHES: Branches = { repo: "", current: "", branches: [] };

export interface RunOnDeviceDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The task the run belongs to; absent: a new task is made for it in the room picked here. */
  taskId?: number;
  taskTitle?: string;
}

/**
 * Runs a task on one of your devices (ADR 0038): a machine, a folder and optionally a worktree of its own. The run is
 * attached to its task, so its activity shows in the task's thread. Started without a task, it makes one in the room
 * picked (the project's room by default), then opens it.
 */
export function RunOnDeviceDialog({ open, onOpenChange, taskId, taskTitle }: RunOnDeviceDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const isPreview = useWorkspace((s) => s.connectionMode) === "preview";
  const stateSessions = useWorkspace((s) => s.state?.sessions);
  const stateRooms = useWorkspace((s) => s.state?.rooms);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const { pushToast } = useToast();

  const [runners, setRunners] = useState<{ id: string; label: string }[]>([]);
  const machines = useMemo(() => {
    const map = new Map<string, string>(runners.map((r) => [r.id, r.label]));
    for (const s of stateSessions ?? []) if (!map.has(s.machine)) map.set(s.machine, s.place || s.machine);
    return Array.from(map, ([id, label]) => ({ id, label }));
  }, [runners, stateSessions]);
  // Top-level rooms only (preferring the active Space when available): a task thread is never the home of a new task.
  const rooms = useMemo(() => {
    const top = (stateRooms ?? []).filter((r) => !r.task);
    if (activeSpaceId > 1) {
      const scoped = top.filter((r) => (r.space ?? 1) === activeSpaceId);
      if (scoped.length > 0) return scoped;
    }
    return top;
  }, [activeSpaceId, stateRooms]);
  const [roomId, setRoomId] = useState<string>("");
  const [computePreview, setComputePreview] = useState<ComputePreviewResponse | null>(null);

  const [machine, setMachine] = useState<string>(machines[0]?.id ?? "workstation-1");
  const [cwd, setCwd] = useState<string>(isPreview ? "~/workspace/opensecond" : "");
  const [folders, setFolders] = useState<FolderEntry[]>(() => (isPreview ? PREVIEW_FOLDER_LISTING.folders : []));
  const [isGitRepo, setIsGitRepo] = useState<boolean>(isPreview);
  const [branches, setBranches] = useState<Branches>(() => (isPreview ? PREVIEW_BRANCHES : EMPTY_BRANCHES));
  const [selectedBranch, setSelectedBranch] = useState<string>(() => (isPreview ? PREVIEW_BRANCHES.current : ""));
  const [useWorktree, setUseWorktree] = useState<boolean>(false);
  const [model, setModel] = useState("");
  const [effort, setEffort] = useState<Effort>("");
  // Models and their reasoning choices come from the picker of the room the run belongs to.
  const pickerSrc = useMemo(() => ({ client, preview: isPreview }), [client, isPreview]);
  const pickerRoom = Number.parseInt(roomId, 10) || activeRoom;
  const picker = usePicker(pickerSrc, pickerRoom);
  useEffect(() => {
    if (open) loadPicker(pickerSrc, pickerRoom);
  }, [open, pickerRoom, pickerSrc]);
  const models = modelChoices(picker, machine);
  const reasoning = reasoningOf(findModel(picker, model));
  const effortNow = reasoning?.choices?.some((c) => c.value === effort) ? effort : (reasoning?.default ?? "");
  const effectiveSpaceId = useMemo(() => {
    const r = rooms.find((rm) => rm.id === pickerRoom);
    return r?.space ?? activeSpaceId;
  }, [activeSpaceId, pickerRoom, rooms]);

  useEffect(() => {
    if (!open || !client || isPreview) {
      setComputePreview(null);
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .previewCompute({ spaceId: effectiveSpaceId, actor: { kind: "task_worker", profile: "coding", taskId: 1 } }, ctrl.signal)
      .then((res) => {
        if (!ctrl.signal.aborted && res?.selected && res?.directive) setComputePreview(res);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setComputePreview(null);
      });
    return () => ctrl.abort();
  }, [client, effectiveSpaceId, isPreview, open]);
  const [title, setTitle] = useState<string>("");
  const [prompt, setPrompt] = useState<string>("");
  const [starting, setStarting] = useState(false);

  useEffect(() => {
    if (!open) return;
    setRoomId((prev) => prev || String(rooms.some((r) => r.id === activeRoom) ? activeRoom : (rooms[0]?.id ?? 1)));
    if (!client) return;
    let cancelled = false;
    client
      .listRunners()
      .then((page) => {
        if (cancelled) return;
        setRunners(page.runners.filter((r) => r.connected !== false).map((r) => ({ id: r.name, label: r.place || r.name })));
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [activeRoom, client, open, rooms]);

  // Sync machine fallback if options change
  useEffect(() => {
    if (machines.length > 0 && !machines.some((m) => m.id === machine)) {
      setMachine(machines[0]!.id);
    }
  }, [machine, machines]);

  // Load folder roots / listing when opened or machine changes
  useEffect(() => {
    if (!open) return;
    if (!client) {
      if (isPreview) {
        setFolders(PREVIEW_FOLDER_LISTING.folders);
        setIsGitRepo(true);
        setBranches(PREVIEW_BRANCHES);
      } else {
        setFolders([]);
        setIsGitRepo(false);
        setBranches(EMPTY_BRANCHES);
      }
      return;
    }
    let cancelled = false;
    client
      .listFolders(machine)
      .then((roots) => {
        if (cancelled) return;
        if ("recent" in roots) {
          if (Array.isArray(roots.recent)) {
            const firstPath = roots.recent[0]?.path ?? (Array.isArray(roots.projects) ? roots.projects[0]?.path : undefined) ?? roots.home;
            if (typeof firstPath === "string") setCwd(firstPath);
            setFolders(roots.recent.map((r) => ({ path: r.path, name: r.name, git: r.git })));
          }
        } else {
          if (typeof roots.path === "string") setCwd(roots.path);
          if (Array.isArray(roots.folders)) setFolders(roots.folders);
          if (typeof roots.git === "boolean") setIsGitRepo(roots.git);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [client, isPreview, machine, open]);

  // Inspect folder & git branches when cwd changes
  const browseFolder = (targetPath: string) => {
    setCwd(targetPath);
    if (!client) {
      if (isPreview) {
        const match =
          PREVIEW_FOLDERS.recent.find((r) => r.path === targetPath) ?? PREVIEW_FOLDER_LISTING.folders.find((f) => f.path === targetPath);
        setIsGitRepo(Boolean(match?.git ?? true));
      }
      return;
    }
    client
      .listFolders<string>(machine, targetPath)
      .then((listing) => {
        if (typeof listing.path === "string") setCwd(listing.path);
        if (Array.isArray(listing.folders)) setFolders(listing.folders);
        if (typeof listing.git === "boolean") setIsGitRepo(listing.git);
        if (listing.git && typeof listing.path === "string") {
          client
            .listBranches(machine, listing.path)
            .then((b) => {
              setBranches(b);
              setSelectedBranch(b.current);
            })
            .catch(() => undefined);
        }
      })
      .catch(() => undefined);
  };

  const handleStart = async () => {
    const cleanPrompt = prompt.trim();
    if (!cleanPrompt || !cwd.trim()) return;
    const cleanTitle = (taskId ? taskTitle : title.trim()) || cleanPrompt.slice(0, 60);
    setStarting(true);
    try {
      let openTask: number | null = taskId ?? null;
      let startedSessionId: string | null = null;
      const targetRoomId = Number.parseInt(roomId, 10) || 1;
      if (client) {
        const res = await client.startSession({
          machine,
          cwd: cwd.trim(),
          text: cleanPrompt,
          ...(model ? { model } : {}),
          ...(effortNow ? { effort: effortNow } : {}),
          files: [],
          title: cleanTitle,
          ...(useWorktree && selectedBranch ? { worktree: { branch: selectedBranch } } : {}),
        });
        startedSessionId = res.id ?? null;
        if (startedSessionId && taskId) {
          await client.moveSessionToTask(startedSessionId, taskId);
        } else if (startedSessionId) {
          const tracked = await client.trackSession(startedSessionId, { room: targetRoomId, title: cleanTitle });
          openTask = tracked.task;
        }
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "success", title: "Running on device", description: cleanTitle });
      onOpenChange(false);
      if (openTask) {
        openThreadInPane(store, { kind: "task", taskId: openTask, roomId: targetRoomId });
      } else if (startedSessionId) {
        openThreadInPane(store, { kind: "session", sessionId: startedSessionId, roomId: targetRoomId });
      } else {
        store.getState().navigate({ kind: "room", roomId: targetRoomId });
      }
      setPrompt("");
      setTitle("");
    } catch (err: unknown) {
      pushToast({
        tone: "danger",
        title: "Could not start the run",
        description: err instanceof Error ? err.message : "The device refused the request.",
      });
    } finally {
      setStarting(false);
    }
  };

  const safeCwd = typeof cwd === "string" ? cwd : "";
  const parentPath = safeCwd.includes("/") ? safeCwd.slice(0, safeCwd.lastIndexOf("/")) || "/" : safeCwd;

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={taskId ? "Run on device" : "Run task on device"}
      description={
        taskId
          ? `Runs ${taskTitle ?? "this task"} on one of your devices; its activity shows in the task thread.`
          : "Starts a new task and runs it on one of your devices, in a folder or a worktree of its own."
      }
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={starting}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={starting}
            disabled={!prompt.trim() || !cwd.trim() || starting}
            iconLeft={<Icon name="play" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => fireAndForget(handleStart())}
          >
            Run
          </Button>
        </>
      }
    >
      <DialogBody>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Select
            label="Machine"
            value={machine}
            onChange={setMachine}
            options={
              machines.length > 0
                ? machines.map((m) => ({ value: m.id, label: m.label }))
                : [{ value: "workstation-1", label: "Workstation" }]
            }
          />
          <Select label="Model" value={model} onChange={setModel} options={[{ value: "", label: "Device default" }, ...models]} />
        </div>

        {/* Folder Picker */}
        <div className="flex flex-col gap-1.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-caption font-medium text-[var(--eh-text)]">Working directory</span>
            <div className="flex items-center gap-1.5">
              {isGitRepo && (
                <Badge tone="info" icon={<Icon name="folder-git" className="h-3 w-3" aria-hidden="true" />}>
                  Git repo
                </Badge>
              )}
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="chevron-up" className="h-3 w-3" aria-hidden="true" />}
                onClick={() => browseFolder(parentPath)}
              >
                Up
              </Button>
            </div>
          </div>

          <Input value={cwd} onChange={(e) => setCwd(e.target.value)} monospace inputSize="sm" aria-label="Working directory path" />

          {folders.length > 0 && (
            <div className="mt-1 flex max-h-28 flex-wrap gap-1.5 overflow-y-auto">
              {folders.map((entry) => (
                <button
                  key={entry.path}
                  type="button"
                  onClick={() => browseFolder(entry.path)}
                  className="inline-flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-caption text-[var(--eh-text)] transition-colors hover:border-[var(--eh-text)]/40 hover:bg-[var(--eh-hover)]"
                >
                  {entry.git ? (
                    <Icon name="folder-git" className="h-3.5 w-3.5 text-[var(--eh-text)]" aria-hidden="true" />
                  ) : (
                    <Icon name="folder" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" aria-hidden="true" />
                  )}
                  <span>{entry.name}</span>
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Branch + Worktree */}
        {isGitRepo && (
          <div className="grid grid-cols-1 items-end gap-3 sm:grid-cols-2">
            <Select
              label="Git branch"
              value={selectedBranch}
              onChange={setSelectedBranch}
              options={branches.branches.map((b) => ({
                value: b,
                label: b === branches.current ? `${b} (current)` : b,
                icon: <Icon name="git-branch" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" aria-hidden="true" />,
              }))}
            />
            <div className="pb-1">
              <Switch
                checked={useWorktree}
                onCheckedChange={setUseWorktree}
                label="Isolated worktree"
                description="Run in a clean temporary worktree off this branch."
              />
            </div>
          </div>
        )}

        {reasoning?.choices && (
          <div className="flex flex-col gap-1.5">
            <span className="text-caption font-medium text-[var(--eh-text)]">{reasoning.label}</span>
            <SegmentedControl
              size="sm"
              fullWidth
              aria-label={reasoning.label}
              value={effortNow}
              onChange={setEffort}
              options={reasoning.choices}
            />
          </div>
        )}

        {!taskId && (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Input label="Task title" placeholder="What this run is for…" value={title} onChange={(e) => setTitle(e.target.value)} />
            <Select
              label="Room"
              value={roomId}
              onChange={setRoomId}
              options={rooms.length > 0 ? rooms.map((r) => ({ value: String(r.id), label: r.name })) : [{ value: "1", label: "Main" }]}
            />
          </div>
        )}

        <Textarea
          label="Initial instruction"
          placeholder="Describe what the agent should investigate or build…"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          rows={3}
          maxRows={8}
        />

        {computePreview && (
          <div
            data-testid="run-compute-preview"
            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption"
          >
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">
              <Icon name="cpu" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
              <span className="font-medium text-[var(--eh-text)]">
                {computePreview.selected.driver} · {computePreview.selected.model}
              </span>
              <span className="text-[var(--eh-text-faint)]">on {computePreview.selected.device}</span>
              <Badge tone="neutral">{computePreview.selected.continuationFamily}</Badge>
              {computePreview.selected.costClass && <Badge tone="neutral">{computePreview.selected.costClass.replace(/_/g, " ")}</Badge>}
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {computePreview.requiresCrossEngineHandoff && <Badge tone="warn">Lossless cross-engine handoff</Badge>}
              {computePreview.swarm && (
                <Badge tone={computePreview.swarm.requiresOwnerApproval ? "warn" : "neutral"}>
                  {computePreview.swarm.mode.mode.replace(/_/g, " ")}
                </Badge>
              )}
            </div>
          </div>
        )}
      </DialogBody>
    </Dialog>
  );
}
