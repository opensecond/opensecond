import { useEffect, useMemo, useRef, useState, type DragEvent } from "react";
import type {
  ChatMsg,
  ConnectionView,
  Fact,
  LinkKind,
  NodeCard,
  NodeLink,
  Note,
  PinnedMessage,
  RosterAgent,
  RoomTargetPage,
  ScopeView,
  SpaceView,
} from "@/api/types.ts";
import { Button, CastTile, Icon, Input, LogoTile, Textarea, cn, useToast } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { DeleteChannelDialog } from "@/features/shell/ChannelDialogs.tsx";
import {
  AGENT_MODE_LABEL,
  canDeleteChannel,
  eligibleRosterAgents,
  normalizeAgentMode,
  roomRoster,
  rosterName,
  spaceAgents,
} from "@/features/shell/channels.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useScopeActions } from "@/features/shell/useScopeActions.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { roleForWho } from "./castWho.ts";
import { demoContextForRoom } from "./demoData.ts";
import {
  isRightSidebarDemo,
  isW1SidebarDemo,
  openRoomSidebarGroupInfo,
  patchRoomPreviewEdits,
  useRoomPreviewEdits,
  useRoomSidebar,
  type PreviewPinnedFile,
} from "./roomSidebarStore.ts";
import { collectChannelOutputs, formatRelativeAgo, type ChannelOutputItem, type ChannelThreadItem } from "./threadModel.ts";

const FAINT_ICON_CLS = "h-4 w-4 shrink-0 text-[var(--eh-text-faint)]";
const EMPTY_LIST_CLS = "text-list text-[var(--eh-text-faint)]";
const EMPTY_MESSAGES: readonly ChatMsg[] = [];
const EMPTY_PINNED: readonly PinnedMessage[] = [];

export interface ContextTabViewProps {
  roomId: number;
  roomName: string;
  threads: readonly ChannelThreadItem[];
  onOpenExternal: (url: string) => void;
  /** `w1`: under the room's header, with no tab bar above it (W1.3). Only the spacing differs. */
  layout?: "panel" | "w1";
}

/** How many files Context lists before "See all". */
const FILES_PREVIEW = 2;

function outputIcon(kind: ChannelOutputItem["kind"]) {
  if (kind === "pr") return "git-branch" as const;
  if (kind === "image") return "image-plus" as const;
  if (kind === "html") return "file-code" as const;
  return "file-text" as const;
}

/** Context tab (`RC5`) with Instructions, Pinned dropzone, Workspace target, Memory, Files & outputs, and quiet bottom strip. */
export function ContextTabView({ roomId, roomName, threads, onOpenExternal, layout = "panel" }: ContextTabViewProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const roomMessages = useWorkspace((s) => s.roomMessages[roomId] ?? EMPTY_MESSAGES);
  const pinnedMsgs = useWorkspace((s) => s.pinnedByRoom[roomId] ?? EMPTY_PINNED);
  const storeSpaces = useWorkspace((s) => s.spaces);
  const storeConnections = useWorkspace((s) => s.connectionsCache);
  const demoVariant = useRoomSidebar((s) => s.demoVariant);
  const edits = useRoomPreviewEdits(roomId);
  const scopeActions = useScopeActions();
  const { pushToast } = useToast();
  const toastErr = (title: string, err: unknown, fallback = "Error") =>
    pushToast({ title, description: err instanceof Error ? err.message : fallback, tone: "danger" });

  const isPreview = connectionMode === "preview";
  const isDemo = isPreview && isRightSidebarDemo(demoVariant);
  // The W1 demo shows its own Context whole, never the older preview's card, links, files or roster.
  const isW1 = isPreview && isW1SidebarDemo(demoVariant);
  const demoData = useMemo(() => demoContextForRoom(roomId, demoVariant), [demoVariant, roomId]);

  const [fetchedCard, setFetchedCard] = useState<NodeCard | null | undefined>(undefined);
  const [fetchedLinks, setFetchedLinks] = useState<NodeLink[] | null | undefined>(undefined);
  const [fetchedTarget, setFetchedTarget] = useState<RoomTargetPage | null>(null);
  const [fetchedScope, setFetchedScope] = useState<ScopeView | null>(null);
  const [fetchedFacts, setFetchedFacts] = useState<Fact[] | null>(null);
  const [fetchedNotes, setFetchedNotes] = useState<Note[] | null>(null);
  const [fetchedSpaces, setFetchedSpaces] = useState<SpaceView[] | null>(null);
  const [fetchedConnections, setFetchedConnections] = useState<ConnectionView[] | null>(null);

  const [editingCard, setEditingCard] = useState(false);
  const [cardDraft, setCardDraft] = useState("");
  const [savingCard, setSavingCard] = useState(false);

  const [dragOverPin, setDragOverPin] = useState(false);
  const pinInputRef = useRef<HTMLInputElement | null>(null);

  const [editingTarget, setEditingTarget] = useState(false);
  const [targetMachine, setTargetMachine] = useState("auto");
  const [targetFolder, setTargetFolder] = useState("");
  const [savingTarget, setSavingTarget] = useState(false);

  const [addingFact, setAddingFact] = useState(false);
  const [factDraft, setFactDraft] = useState("");
  const [savingFact, setSavingFact] = useState(false);
  const [forgettingId, setForgettingId] = useState<string | null>(null);

  const [notesExpanded, setNotesExpanded] = useState(false);
  const [noteDraft, setNoteDraft] = useState("");
  const [savingNote, setSavingNote] = useState(false);

  const [sortMode] = useState<"edited" | "name">("edited");
  const [showAllFiles, setShowAllFiles] = useState(false);
  const [showAgentEditor, setShowAgentEditor] = useState(false);
  const [showLinkEditor, setShowLinkEditor] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [linkTargetRoom, setLinkTargetRoom] = useState<number | null>(null);
  const [linkKind, setLinkKind] = useState<LinkKind>("informs");
  const [savingLink, setSavingLink] = useState(false);

  const room = state?.rooms?.find((r) => r.id === roomId);
  const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const activeSpaceId = room?.space ?? fetchedScope?.space ?? store.getState().activeSpaceId ?? 1;

  // Load live context data when connected to a real server.
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) return undefined;
    let cancelled = false;
    const spaceFilter = activeSpaceId > 0 ? { spaceId: activeSpaceId } : undefined;
    Promise.all([
      client.roomCard(roomId).catch(() => null),
      client.roomLinks(roomId).catch(() => null),
      client.getRoomTarget(roomId).catch(() => null),
      client.roomScope(roomId).catch(() => null),
      client.getFacts(spaceFilter).catch(() => null),
      client.listNotes().catch(() => null),
      client.listSpaces().catch(() => null),
      client.listConnections(activeSpaceId > 0 ? { space: activeSpaceId } : undefined).catch(() => null),
    ])
      .then(([cardRes, linksRes, targetRes, scopeRes, factsRes, notesRes, spacesRes, connsRes]) => {
        if (cancelled) return;
        if (cardRes) setFetchedCard(cardRes.card ?? null);
        if (linksRes && Array.isArray(linksRes.links)) setFetchedLinks(linksRes.links);
        if (targetRes) {
          setFetchedTarget(targetRes);
          if (targetRes.target === "auto") {
            setTargetMachine("auto");
            setTargetFolder(targetRes.current?.folder ?? "");
          } else {
            setTargetMachine(targetRes.target.machine);
            setTargetFolder(targetRes.target.cwd);
          }
        }
        if (scopeRes) setFetchedScope(scopeRes);
        if (factsRes && Array.isArray(factsRes.facts)) setFetchedFacts(factsRes.facts);
        if (notesRes && Array.isArray(notesRes.notes)) setFetchedNotes(notesRes.notes);
        if (spacesRes && Array.isArray(spacesRes.spaces)) setFetchedSpaces(spacesRes.spaces);
        if (connsRes && Array.isArray(connsRes.connections)) setFetchedConnections(connsRes.connections);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [activeSpaceId, isPreview, roomId, store]);

  const card: NodeCard | null =
    edits.card !== undefined
      ? edits.card
      : fetchedCard !== undefined
        ? fetchedCard
        : state?.nodeCard?.room === roomId && !isW1
          ? state.nodeCard
          : isDemo
            ? demoData.card
            : null;

  const links: NodeLink[] = useMemo(() => {
    if (edits.links != null) return edits.links;
    if (Array.isArray(fetchedLinks)) return fetchedLinks;
    const fromState = (state?.nodeLinks ?? []).filter((l) => l.from === roomId || l.to === roomId);
    if (fromState.length > 0 && !isW1) return fromState;
    return isDemo ? demoData.links : [];
  }, [demoData.links, edits.links, fetchedLinks, isDemo, isW1, roomId, state?.nodeLinks]);

  const facts: Fact[] = useMemo(() => {
    if (edits.facts != null) return edits.facts;
    if (Array.isArray(fetchedFacts)) return fetchedFacts;
    return isDemo ? demoData.facts : [];
  }, [demoData.facts, edits.facts, fetchedFacts, isDemo]);

  const notes: Note[] = useMemo(() => {
    if (edits.notes != null) return edits.notes;
    if (Array.isArray(fetchedNotes)) return fetchedNotes;
    return isDemo ? demoData.notes : [];
  }, [demoData.notes, edits.notes, fetchedNotes, isDemo]);

  const pinnedUploads: PreviewPinnedFile[] = edits.pinnedFiles ?? [];
  const messagePinnedFiles = useMemo(() => pinnedMsgs.filter((p) => p.file != null), [pinnedMsgs]);

  const workspaceMeta = useMemo(() => {
    if (edits.targetOverride) {
      return {
        folder: edits.targetOverride.folder,
        device: edits.targetOverride.device,
        mode: edits.targetOverride.mode,
        spaceName: isDemo ? demoData.spaceName : "Personal space",
        apps: isDemo ? demoData.apps : [],
      };
    }
    const allSpaces = fetchedSpaces ?? storeSpaces;
    const spaceName = allSpaces.find((s) => s.id === activeSpaceId)?.name ?? (isDemo ? demoData.spaceName : "Personal space");
    const conns = (fetchedConnections ?? storeConnections)
      .filter((c) => c.state === "connected")
      .slice(0, 4)
      .map((c) => c.label || c.connector);
    if (fetchedTarget) {
      const targetObj = fetchedTarget.target === "auto" ? null : fetchedTarget.target;
      const folder = targetObj ? targetObj.cwd || fetchedTarget.current?.folder || roomName : fetchedTarget.current?.folder || roomName;
      const device = targetObj
        ? ((fetchedTarget.huts ?? []).find((h) => h.machine === targetObj.machine)?.label ?? targetObj.machine)
        : fetchedTarget.current?.label || "This computer";
      const mode = targetObj ? (targetObj.worktree ? "Worktree" : "Default") : "Auto";
      return { folder, device, mode, spaceName, apps: conns };
    }
    if (isDemo) {
      return {
        folder: demoData.folder,
        device: demoData.device,
        mode: demoData.mode,
        spaceName: demoData.spaceName,
        apps: demoData.apps,
      };
    }
    return {
      folder: state?.roomTarget?.folder || roomName.toLowerCase().replace(/\s+/g, "-"),
      device: state?.roomTarget?.label || "This computer",
      mode: "Default",
      spaceName,
      apps: conns,
    };
  }, [
    activeSpaceId,
    demoData,
    edits.targetOverride,
    fetchedConnections,
    fetchedSpaces,
    fetchedTarget,
    isDemo,
    roomName,
    state?.roomTarget,
    storeConnections,
    storeSpaces,
  ]);

  const outputs = useMemo(() => {
    if (isW1) return demoData.outputs;
    const collected = collectChannelOutputs(roomMessages, pinnedMsgs, state?.issues ?? [], threads, sortMode);
    if (isDemo) {
      const existing = new Set(collected.map((o) => o.title));
      const merged = [...demoData.outputs.filter((o) => !existing.has(o.title)), ...collected];
      if (sortMode === "name") return merged.sort((a, b) => a.title.localeCompare(b.title));
      return merged.sort((a, b) => {
        const am = a.updatedAt ? Date.parse(a.updatedAt) : 0;
        const bm = b.updatedAt ? Date.parse(b.updatedAt) : 0;
        return bm - am;
      });
    }
    return collected;
  }, [demoData.outputs, isDemo, isW1, pinnedMsgs, roomMessages, sortMode, state?.issues, threads]);

  const availableAgents = useMemo(() => spaceAgents(state, mainRoom), [mainRoom, state]);
  const roster = useMemo(() => {
    if (fetchedScope?.agents?.length) return fetchedScope.agents;
    const r = roomRoster(room);
    return r;
  }, [fetchedScope?.agents, room]);

  const rosterSummary = useMemo(() => {
    if (isW1) return demoData.agents;
    if (roster.length > 0) {
      return roster.map((entry) => ({
        id: entry.agent,
        name: rosterName(entry, availableAgents),
        mode: entry.mode,
      }));
    }
    return isDemo ? demoData.agents : [];
  }, [availableAgents, demoData.agents, isDemo, isW1, roster]);

  const eligibility = useMemo(() => eligibleRosterAgents(availableAgents, room, roster), [availableAgents, room, roster]);
  const peerRooms = useMemo(() => (state?.rooms ?? []).filter((r) => r.id !== roomId && r.active && !r.task), [roomId, state?.rooms]);

  const handleSaveCard = async () => {
    const trimmed = cardDraft.trim();
    if (!trimmed || savingCard) return;
    setSavingCard(true);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          card: { room: roomId, summary: trimmed, updatedAt: new Date().toISOString() },
        }));
        setEditingCard(false);
        pushToast({ title: "Instructions saved", tone: "success" });
        return;
      }
      const next = await client.setRoomCard(roomId, { summary: trimmed });
      setFetchedCard(next);
      store.setState((prev) => (prev.state ? { state: { ...prev.state, nodeCard: next } } : prev));
      setEditingCard(false);
      pushToast({ title: "Instructions saved", tone: "success" });
    } catch (err) {
      toastErr("Could not save instructions", err);
    } finally {
      setSavingCard(false);
    }
  };

  const handlePinFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const client = store.getState().getClient();
    for (const file of Array.from(files)) {
      const isImage = file.type.startsWith("image/");
      if (!client || isPreview) {
        const entry: PreviewPinnedFile = {
          id: `pin-${Date.now()}-${file.name}`,
          file: { name: file.name, url: `preview://${file.name}`, kind: isImage ? "image" : "file" },
          addedAt: new Date().toISOString(),
        };
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          pinnedFiles: [entry, ...(prev.pinnedFiles ?? [])],
        }));
        pushToast({ title: "Pinned file", description: file.name, tone: "success" });
        continue;
      }
      try {
        const uploaded = await client.uploadFile(file, file.name, file.type || "application/octet-stream");
        const entry: PreviewPinnedFile = {
          id: `pin-${Date.now()}-${uploaded.name}`,
          file: uploaded,
          addedAt: new Date().toISOString(),
        };
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          pinnedFiles: [entry, ...(prev.pinnedFiles ?? [])],
        }));
        const talk = await client.postTalk({ room: roomId, text: `Pinned ${uploaded.name}`, files: [uploaded] }).catch(() => null);
        if (talk?.id) {
          await client.pinMessage(talk.id).catch(() => undefined);
          await store
            .getState()
            .refreshRoomState(roomId)
            .catch(() => undefined);
        }
        pushToast({ title: "Pinned file", description: uploaded.name, tone: "success" });
      } catch (err) {
        toastErr("Could not pin file", err, file.name);
      }
    }
  };

  const handlePinDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setDragOverPin(false);
    handlePinFiles(e.dataTransfer?.files ?? null).catch(() => undefined);
  };

  const handleSaveTarget = async () => {
    if (savingTarget) return;
    setSavingTarget(true);
    const cleanFolder = targetFolder.trim() || ".";
    const nextTarget = targetMachine === "auto" ? ("auto" as const) : { machine: targetMachine, cwd: cleanFolder };
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          targetOverride: {
            folder: cleanFolder === "." ? demoData.folder : cleanFolder,
            device: targetMachine === "auto" ? "This computer" : targetMachine,
            mode: targetMachine === "auto" ? "Auto" : "Default",
            raw: nextTarget,
          },
        }));
        setEditingTarget(false);
        pushToast({ title: "Workspace updated", tone: "success" });
        return;
      }
      await store.getState().setRoomTarget(roomId, { target: nextTarget });
      const fresh = await client.getRoomTarget(roomId).catch(() => null);
      if (fresh) setFetchedTarget(fresh);
      setEditingTarget(false);
      pushToast({ title: "Workspace updated", tone: "success" });
    } catch (err) {
      toastErr("Could not update workspace", err);
    } finally {
      setSavingTarget(false);
    }
  };

  const handleAddFact = async () => {
    const trimmed = factDraft.trim();
    if (!trimmed || savingFact) return;
    setSavingFact(true);
    const title = trimmed.slice(0, 60);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        const nextFact: Fact = {
          id: `mem-${Date.now()}`,
          category: "preferences",
          title,
          text: trimmed,
          source: "You said it · today",
          updated: new Date().toISOString(),
        };
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          facts: [nextFact, ...(prev.facts ?? (isDemo ? demoData.facts : []))],
        }));
        setFactDraft("");
        setAddingFact(false);
        pushToast({ title: "Saved to memory", tone: "success" });
        return;
      }
      await client.applySettings({
        factSet: { category: "preferences", title, text: trimmed, project: roomName },
      });
      const fresh = await client.getFacts(activeSpaceId > 0 ? { spaceId: activeSpaceId } : undefined).catch(() => null);
      if (fresh && Array.isArray(fresh.facts)) setFetchedFacts(fresh.facts);
      setFactDraft("");
      setAddingFact(false);
      pushToast({ title: "Saved to memory", tone: "success" });
    } catch (err) {
      toastErr("Could not save memory", err);
    } finally {
      setSavingFact(false);
    }
  };

  const handleForgetFact = async (fact: Fact) => {
    if (forgettingId) return;
    setForgettingId(fact.id);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          facts: (prev.facts ?? (isDemo ? demoData.facts : [])).filter((f) => f.id !== fact.id),
        }));
        pushToast({ title: "Forgot memory item", tone: "info" });
        return;
      }
      const preview = await client.getFactForgetPreview(fact.id).catch(() => null);
      const pieces = preview?.pieces?.map((p) => p.id) ?? [];
      await client.applySettings({ factForget: { id: fact.id, pieces } });
      const fresh = await client.getFacts(activeSpaceId > 0 ? { spaceId: activeSpaceId } : undefined).catch(() => null);
      if (fresh && Array.isArray(fresh.facts)) setFetchedFacts(fresh.facts);
      pushToast({ title: "Forgot memory item", tone: "info" });
    } catch (err) {
      toastErr("Could not forget memory", err);
    } finally {
      setForgettingId(null);
    }
  };

  const handleAddNote = async () => {
    const text = noteDraft.trim();
    if (!text || savingNote) return;
    setSavingNote(true);
    const uid = `note-${Date.now()}`;
    const nowIso = new Date().toISOString();
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        const created: Note = {
          uid,
          who: "owner",
          day: nowIso.slice(0, 10),
          at: nowIso,
          text,
          created: nowIso,
          updated: nowIso,
        };
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          notes: [created, ...(prev.notes ?? (isDemo ? demoData.notes : []))],
        }));
        setNoteDraft("");
        return;
      }
      await client.saveNote({ uid, text, at: nowIso });
      const fresh = await client.listNotes().catch(() => null);
      if (fresh && Array.isArray(fresh.notes)) setFetchedNotes(fresh.notes);
      setNoteDraft("");
    } catch (err) {
      toastErr("Could not save note", err);
    } finally {
      setSavingNote(false);
    }
  };

  const handleAddAgent = (agentId: string) => {
    const next: RosterAgent[] = [
      ...roster.map((e) => ({
        agent: e.agent,
        mode: e.mode,
        lanePolicy: e.lanePolicy === "per_agent" ? ("per_agent" as const) : ("per_channel" as const),
      })),
      { agent: agentId, mode: "mention" },
    ];
    scopeActions
      .setRoster(roomId, next)
      .then((view) => {
        if (view) setFetchedScope(view);
      })
      .catch(() => undefined);
  };

  const handleAddLink = async () => {
    const target = linkTargetRoom ?? peerRooms[0]?.id ?? null;
    if (!target || savingLink) return;
    setSavingLink(true);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        const peerName = peerRooms.find((r) => r.id === target)?.name ?? `Channel ${target}`;
        const created: NodeLink = {
          id: Date.now(),
          from: roomId,
          to: target,
          peer: target,
          peerName,
          kind: linkKind,
          direction: "outgoing",
          note: `Reads from #${peerName}`,
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
        };
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          links: [...(prev.links ?? (isDemo ? demoData.links : [])), created],
        }));
        setShowLinkEditor(false);
        return;
      }
      const res = await client.setRoomLink(roomId, { to: target, kind: linkKind });
      const fresh = await client.roomLinks(roomId).catch(() => null);
      if (fresh?.links) setFetchedLinks(fresh.links);
      else setFetchedLinks((prev) => [...(prev ?? []), res.link]);
      setShowLinkEditor(false);
    } catch (err) {
      toastErr("Could not link channel", err);
    } finally {
      setSavingLink(false);
    }
  };

  const handleOpenOutput = (item: ChannelOutputItem) => {
    if (item.kind === "html" && item.url) {
      store
        .getState()
        .openReport(item.title, item.url)
        .catch(() => undefined);
      return;
    }
    if (item.file) {
      store.getState().openFileViewer(item.file, "modal");
      return;
    }
    if (item.url) {
      onOpenExternal(item.url);
    }
  };

  const demoPins = isDemo && pinnedUploads.length === 0 && messagePinnedFiles.length === 0 ? (demoData.pinned ?? []) : [];
  const appMarks = isDemo ? (demoData.appMarks ?? []) : workspaceMeta.apps.map((a) => a.toLowerCase().replace(/\s+/g, "-"));
  const filesTotal = Math.max(outputs.length, isDemo ? (demoData.filesTotal ?? 0) : 0);
  const filesFolded = !showAllFiles && filesTotal > FILES_PREVIEW + 1;
  const shownOutputs = filesFolded ? outputs.slice(0, FILES_PREVIEW) : outputs;
  const mainRoomId = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const currentRoomRow = state?.rooms?.find((r) => r.id === roomId);
  const deletable = canDeleteChannel(currentRoomRow, { mainId: mainRoomId, agents: state?.agents });

  const sectionCls = "border-b border-[var(--eh-border-subtle)] py-4 last:border-b-0";
  const headCls = "mb-2 flex items-center justify-between gap-2 text-list font-medium text-[var(--eh-text-muted)]";
  const actionCls = "text-list font-medium text-[var(--eh-text)] underline-offset-[3px] hover:underline";
  const lineCls = "flex min-h-8 items-center gap-[11px] text-body text-[var(--eh-text)]";

  return (
    <div data-testid="context-tab-view" data-layout={layout} className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="min-h-0 flex-1 overflow-y-auto px-6">
        {/* Instructions */}
        <section data-testid="context-instructions" className={sectionCls}>
          <div className={headCls}>
            <h3>Instructions</h3>
            {!editingCard && (
              <button
                type="button"
                data-testid="context-instructions-edit"
                onClick={() => {
                  setCardDraft(card?.summary ?? "");
                  setEditingCard(true);
                }}
                className={actionCls}
              >
                Edit
              </button>
            )}
          </div>
          {editingCard ? (
            <div className="flex flex-col gap-2">
              <Textarea
                data-testid="context-instructions-input"
                value={cardDraft}
                onChange={(e) => setCardDraft(e.target.value)}
                rows={3}
                maxRows={6}
                placeholder="How teammates should work in this chat…"
                autoFocus
              />
              <div className="flex items-center justify-end gap-1.5">
                <Button size="sm" variant="ghost" onClick={() => setEditingCard(false)}>
                  Cancel
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="context-instructions-save"
                  loading={savingCard}
                  disabled={!cardDraft.trim()}
                  onClick={() => {
                    handleSaveCard().catch(() => undefined);
                  }}
                >
                  Save
                </Button>
              </div>
            </div>
          ) : (
            <p className={cn("text-body leading-[1.5]", card?.summary ? "text-[var(--eh-text)]" : "text-[var(--eh-text-faint)]")}>
              {card?.summary || "Tell teammates how to work in this chat."}
            </p>
          )}
        </section>

        {/* Pinned: drop a file anywhere on the section to pin it */}
        <section
          data-testid="context-pin-dropzone"
          onDragOver={(e) => {
            e.preventDefault();
            if (!dragOverPin) setDragOverPin(true);
          }}
          onDragLeave={() => setDragOverPin(false)}
          onDrop={handlePinDrop}
          className={cn(
            sectionCls,
            "transition-colors",
            dragOverPin && "bg-[var(--eh-selected-bg)] outline-2 outline-offset-4 outline-[var(--eh-border-heavy)] outline-dashed",
          )}
        >
          <div data-testid="context-pinned">
            <div className={headCls}>
              <h3>Pinned</h3>
              <button type="button" onClick={() => pinInputRef.current?.click()} className={actionCls}>
                + Pin
              </button>
            </div>
            <input
              ref={pinInputRef}
              type="file"
              multiple
              className="hidden"
              onChange={(e) => {
                handlePinFiles(e.target.files).catch(() => undefined);
                e.target.value = "";
              }}
            />
            {demoPins.length === 0 && pinnedUploads.length === 0 && messagePinnedFiles.length === 0 ? (
              <p className={EMPTY_LIST_CLS}>{dragOverPin ? "Drop to pin it here" : "Drag a file here to pin it"}</p>
            ) : (
              <div className="flex flex-col">
                {demoPins.map((pin) => (
                  <div key={pin.id} className={lineCls}>
                    <Icon name="file-text" className={FAINT_ICON_CLS} aria-hidden="true" />
                    <span className="min-w-0 truncate">{pin.name}</span>
                    {pin.meta && <span className="ml-auto shrink-0 text-meta text-[var(--eh-text-faint)]">{pin.meta}</span>}
                  </div>
                ))}
                {pinnedUploads.map((item) => (
                  <div key={item.id} className={cn(lineCls, "group")}>
                    <Icon name="file-text" className={FAINT_ICON_CLS} aria-hidden="true" />
                    <button
                      type="button"
                      onClick={() => store.getState().openFileViewer(item.file, "modal")}
                      className="min-w-0 truncate text-left hover:underline"
                    >
                      {item.file.name}
                    </button>
                    <button
                      type="button"
                      aria-label={`Unpin ${item.file.name}`}
                      onClick={() =>
                        patchRoomPreviewEdits(roomId, (prev) => ({
                          ...prev,
                          pinnedFiles: (prev.pinnedFiles ?? []).filter((f) => f.id !== item.id),
                        }))
                      }
                      className="ml-auto text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover:opacity-100 hover:text-[var(--eh-text)] focus:opacity-100"
                    >
                      <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </div>
                ))}
                {messagePinnedFiles.map((pin) => (
                  <div key={pin.id} className={cn(lineCls, "group")}>
                    <Icon name="file-text" className={FAINT_ICON_CLS} aria-hidden="true" />
                    <button
                      type="button"
                      onClick={() => pin.file && store.getState().openFileViewer(pin.file, "modal")}
                      className="min-w-0 truncate text-left hover:underline"
                    >
                      {pin.file?.name ?? pin.text}
                    </button>
                    <button
                      type="button"
                      aria-label={`Unpin ${pin.file?.name ?? "message"}`}
                      onClick={() => {
                        store
                          .getState()
                          .unpinMessage(roomId, pin.id)
                          .catch(() => undefined);
                      }}
                      className="ml-auto text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover:opacity-100 hover:text-[var(--eh-text)] focus:opacity-100"
                    >
                      <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </section>

        {/* Where the work happens: the folder, its computer and Space, and the apps it can reach */}
        <section data-testid="context-workspace" className={sectionCls}>
          <div className="flex items-center gap-[11px]">
            <button
              type="button"
              data-testid="context-workspace-toggle"
              onClick={() => {
                setTargetFolder(workspaceMeta.folder);
                setEditingTarget((v) => !v);
              }}
              className="flex min-w-0 flex-1 items-center gap-[11px] text-left"
            >
              <Icon name="folder" className={FAINT_ICON_CLS} aria-hidden="true" />
              <span className="min-w-0 leading-[1.4]">
                <span className="block truncate text-body font-semibold text-[var(--eh-text)]">{workspaceMeta.folder}</span>
                <span className="block truncate text-meta text-[var(--eh-text-faint)]">
                  {[workspaceMeta.device, workspaceMeta.spaceName].filter(Boolean).join(" · ")}
                </span>
              </span>
            </button>
            {appMarks.length > 0 && (
              <span className="flex shrink-0 gap-1.5" title={workspaceMeta.apps.join(", ")}>
                <span className="sr-only">{workspaceMeta.apps.join(", ")}</span>
                {appMarks.slice(0, 4).map((key) => {
                  const mark = markForConnector(key);
                  return (
                    <LogoTile
                      key={key}
                      src={mark.logo}
                      mono={mark.mono}
                      className="h-7! w-7! rounded-[10px]! border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]! [&>*]:h-[15px]! [&>*]:w-[15px]!"
                      size="xs"
                    >
                      {mark.icon ? <Icon name={mark.icon} className="h-3.5 w-3.5" aria-hidden="true" /> : null}
                    </LogoTile>
                  );
                })}
              </span>
            )}
          </div>

          {editingTarget && (
            <div data-testid="context-workspace-editor" className="mt-3 flex flex-col gap-2 pl-[27px]">
              <div className="flex items-center gap-2">
                <select
                  aria-label="Target device"
                  value={targetMachine}
                  onChange={(e) => setTargetMachine(e.target.value)}
                  className="h-8 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-input-bg)] px-2 text-caption text-[var(--eh-text)]"
                >
                  <option value="auto">Auto</option>
                  {(fetchedTarget?.huts ?? []).map((hut) => (
                    <option key={hut.machine} value={hut.machine}>
                      {hut.label}
                    </option>
                  ))}
                </select>
                <Input
                  data-testid="context-workspace-folder-input"
                  value={targetFolder}
                  onChange={(e) => setTargetFolder(e.target.value)}
                  placeholder="Folder path"
                  aria-label="Folder path"
                />
              </div>
              <div className="flex justify-end gap-1.5">
                <Button size="sm" variant="ghost" onClick={() => setEditingTarget(false)}>
                  Cancel
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="context-workspace-save"
                  loading={savingTarget}
                  onClick={() => {
                    handleSaveTarget().catch(() => undefined);
                  }}
                >
                  Save
                </Button>
              </div>
            </div>
          )}
        </section>

        {/* Memory: what it keeps, each with Forget; Agent notes folded below */}
        <section data-testid="context-memory" className={sectionCls}>
          <div className={headCls}>
            <h3>Memory</h3>
            <button type="button" data-testid="context-remember-toggle" onClick={() => setAddingFact((v) => !v)} className={actionCls}>
              + Remember
            </button>
          </div>

          {addingFact && (
            <div data-testid="context-remember-form" className="flex items-center gap-1.5 py-1">
              <Input
                data-testid="context-remember-input"
                value={factDraft}
                onChange={(e) => setFactDraft(e.target.value)}
                placeholder="Something to remember"
                aria-label="Memory note"
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    handleAddFact().catch(() => undefined);
                  }
                }}
                autoFocus
              />
              <Button
                size="sm"
                variant="primary"
                data-testid="context-remember-save"
                loading={savingFact}
                disabled={!factDraft.trim()}
                onClick={() => {
                  handleAddFact().catch(() => undefined);
                }}
              >
                Save
              </Button>
            </div>
          )}

          {facts.length === 0 ? (
            <p className={EMPTY_LIST_CLS}>Nothing remembered here yet.</p>
          ) : (
            <div className="flex flex-col">
              {facts.map((fact) => (
                <div
                  key={fact.id}
                  data-testid={`context-fact-${fact.id}`}
                  className="flex items-baseline gap-3.5 py-1 text-body leading-[1.45] text-[var(--eh-text)]"
                >
                  <div className="min-w-0 flex-1">
                    {fact.text}
                    {fact.source && <small className="block text-meta text-[var(--eh-text-faint)]">{fact.source}</small>}
                  </div>
                  <button
                    type="button"
                    data-testid={`context-forget-${fact.id}`}
                    disabled={forgettingId === fact.id}
                    onClick={() => {
                      handleForgetFact(fact).catch(() => undefined);
                    }}
                    className="shrink-0 text-list font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
                  >
                    Forget
                  </button>
                </div>
              ))}
            </div>
          )}

          <div className="mt-1">
            <button
              type="button"
              data-testid="context-agent-notes-toggle"
              aria-expanded={notesExpanded}
              onClick={() => setNotesExpanded((v) => !v)}
              className="flex min-h-[26px] items-center gap-[7px] text-tab text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              <Icon name={notesExpanded ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>Agent notes</span>
              <span className="tabular-nums text-[var(--eh-text-faint)]">{notes.length}</span>
            </button>

            {notesExpanded && (
              <div data-testid="context-agent-notes-list" className="mt-2 flex flex-col gap-2 pl-[21px]">
                {notes.map((n) => (
                  <div key={n.uid} className="flex flex-col gap-0.5 text-tab">
                    <span className="text-[var(--eh-text-muted)]">{n.text}</span>
                    <span className="text-caption text-[var(--eh-text-faint)]">{formatRelativeAgo(n.updated || n.at)}</span>
                  </div>
                ))}
                <div className="flex items-center gap-1.5 pt-1">
                  <Input
                    data-testid="context-add-note-input"
                    value={noteDraft}
                    onChange={(e) => setNoteDraft(e.target.value)}
                    placeholder="Add a note"
                    aria-label="Add agent note"
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        handleAddNote().catch(() => undefined);
                      }
                    }}
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={savingNote}
                    disabled={!noteDraft.trim()}
                    onClick={() => {
                      handleAddNote().catch(() => undefined);
                    }}
                  >
                    Add
                  </Button>
                </div>
              </div>
            )}
          </div>
        </section>

        {/* Files: the latest few, and See all */}
        <section data-testid="context-files" className={sectionCls}>
          <div className={headCls}>
            <h3>Files</h3>
            {filesFolded && (
              <button
                type="button"
                data-testid="context-files-all"
                onClick={() => setShowAllFiles(true)}
                className="text-list font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
              >
                See all {filesTotal}
              </button>
            )}
          </div>

          {outputs.length === 0 ? (
            <p className={EMPTY_LIST_CLS}>No files yet.</p>
          ) : (
            <div className="flex flex-col">
              {shownOutputs.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  data-testid={`context-output-${item.id}`}
                  onClick={() => handleOpenOutput(item)}
                  className={cn(lineCls, "w-full text-left hover:underline")}
                >
                  <Icon name={outputIcon(item.kind)} className={FAINT_ICON_CLS} aria-hidden="true" />
                  <span className="min-w-0 truncate">{item.title}</span>
                  {item.timeLabel && (
                    <span className="ml-auto shrink-0 text-meta tabular-nums text-[var(--eh-text-faint)]">{item.timeLabel}</span>
                  )}
                </button>
              ))}
            </div>
          )}
        </section>

        {/* Teammates: who works in this chat, as the cast */}
        <section data-testid="context-agents-row" className={sectionCls}>
          <div className={headCls}>
            <h3>Teammates</h3>
            <button type="button" data-testid="context-agents-add" onClick={() => setShowAgentEditor((v) => !v)} className={actionCls}>
              + Add
            </button>
          </div>
          {rosterSummary.length === 0 ? (
            <p className={EMPTY_LIST_CLS}>Only the Lead works here.</p>
          ) : (
            <div className="grid grid-cols-5 gap-y-3 text-center text-meta text-[var(--eh-text-muted)]">
              {rosterSummary.map((ag) => (
                <div key={ag.id} className="grid justify-items-center gap-1.5">
                  <CastTile role={roleForWho(ag.id === "main" ? "lead" : ag.id)} size={38} radius={11} />
                  <span className="max-w-full truncate">
                    {ag.name}
                    {ag.mode !== "active" ? ` (${ag.mode === "mention" ? "Mention" : AGENT_MODE_LABEL[normalizeAgentMode(ag.mode)]})` : ""}
                  </span>
                </div>
              ))}
            </div>
          )}
          {showAgentEditor && (
            <div className="mt-3 flex flex-wrap gap-1.5">
              {eligibility.members.length === 0 ? (
                <span className="text-meta text-[var(--eh-text-faint)]">Everyone in this Space is already here.</span>
              ) : (
                eligibility.members.map((ag) => (
                  <Button key={ag.id} size="sm" variant="secondary" onClick={() => handleAddAgent(ag.id)}>
                    {ag.name}
                  </Button>
                ))
              )}
            </div>
          )}
        </section>

        {/* Linked chats, when there are any */}
        {(links.length > 0 || showLinkEditor) && (
          <section data-testid="context-linked-row" className={sectionCls}>
            <div className={headCls}>
              <h3>Linked</h3>
              {peerRooms.length > 0 && (
                <button type="button" data-testid="context-link-add" onClick={() => setShowLinkEditor((v) => !v)} className={actionCls}>
                  + Link
                </button>
              )}
            </div>
            <div className="flex flex-col">
              {links.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => store.getState().navigate({ kind: "room", roomId: l.peer })}
                  className={cn(lineCls, "text-left hover:underline")}
                >
                  <Icon name="link" className={FAINT_ICON_CLS} aria-hidden="true" />
                  <span className="truncate">{l.note || `${l.direction === "incoming" ? "Reads from" : "Links to"} #${l.peerName}`}</span>
                </button>
              ))}
            </div>
            {showLinkEditor && peerRooms.length > 0 && (
              <div className="mt-2 flex items-center gap-1.5">
                <select
                  aria-label="Channel to link"
                  value={linkTargetRoom ?? peerRooms[0]?.id ?? ""}
                  onChange={(e) => setLinkTargetRoom(Number(e.target.value))}
                  className="h-7 min-w-0 flex-1 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-input-bg)] px-2 text-micro text-[var(--eh-text)]"
                >
                  {peerRooms.map((r) => (
                    <option key={r.id} value={r.id}>
                      #{r.name}
                    </option>
                  ))}
                </select>
                <select
                  aria-label="Link kind"
                  value={linkKind}
                  onChange={(e) => setLinkKind(e.target.value)}
                  className="h-7 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-input-bg)] px-2 text-micro text-[var(--eh-text)]"
                >
                  <option value="informs">Informs</option>
                  <option value="depends_on">Depends on</option>
                  <option value="relates_to">Relates to</option>
                </select>
                <Button
                  size="sm"
                  variant="primary"
                  loading={savingLink}
                  onClick={() => {
                    handleAddLink().catch(() => undefined);
                  }}
                >
                  Link
                </Button>
              </div>
            )}
          </section>
        )}

        <section className={sectionCls}>
          <button
            type="button"
            data-testid="context-open-group-info"
            onClick={() => openRoomSidebarGroupInfo(roomId)}
            className="flex w-full items-center justify-between rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-left text-list font-medium text-[var(--eh-text)] hover:border-[var(--eh-border)]"
          >
            <span>Group info &amp; members</span>
            <Icon name="chevron-right" className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
          </button>
        </section>

        {deletable && currentRoomRow && (
          <section data-testid="context-danger-zone" className={sectionCls}>
            <div className={headCls}>
              <h3>Channel</h3>
            </div>
            <Button
              size="sm"
              variant="danger-outline"
              data-testid="context-delete-channel"
              iconLeft={<Icon name="trash" className="h-3.5 w-3.5" aria-hidden="true" />}
              onClick={() => setDeleteOpen(true)}
            >
              Delete channel
            </Button>
          </section>
        )}
      </div>
      {deletable && currentRoomRow && (
        <DeleteChannelDialog open={deleteOpen} onOpenChange={setDeleteOpen} room={{ id: currentRoomRow.id, name: currentRoomRow.name }} />
      )}
    </div>
  );
}
