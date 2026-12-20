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
import { Button, Icon, Input, Textarea, cn, useToast } from "@/design-system/index.ts";
import { eligibleRosterAgents, roomRoster, rosterName, spaceAgents } from "@/features/shell/channels.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useScopeActions } from "@/features/shell/useScopeActions.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { demoContextForRoom } from "./demoData.ts";
import {
  isRightSidebarDemo,
  patchRoomPreviewEdits,
  useRoomPreviewEdits,
  useRoomSidebar,
  type PreviewPinnedFile,
} from "./roomSidebarStore.ts";
import { collectChannelOutputs, formatRelativeAgo, type ChannelOutputItem, type ChannelThreadItem } from "./threadModel.ts";

const EMPTY_MESSAGES: readonly ChatMsg[] = [];
const EMPTY_PINNED: readonly PinnedMessage[] = [];

export interface ContextTabViewProps {
  roomId: number;
  roomName: string;
  threads: readonly ChannelThreadItem[];
  onOpenExternal: (url: string) => void;
}

function outputIcon(kind: ChannelOutputItem["kind"]) {
  if (kind === "pr") return "git-branch" as const;
  if (kind === "image") return "image-plus" as const;
  if (kind === "html") return "file-code" as const;
  return "file-text" as const;
}

/** Context tab (`RC5`) with Instructions, Pinned dropzone, Workspace target, Memory, Files & outputs, and quiet bottom strip. */
export function ContextTabView({ roomId, roomName, threads, onOpenExternal }: ContextTabViewProps) {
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

  const isPreview = connectionMode === "preview";
  const isDemo = isPreview && isRightSidebarDemo(demoVariant);
  const demoData = useMemo(() => demoContextForRoom(roomId), [roomId]);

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

  const [sortMode, setSortMode] = useState<"edited" | "name">("edited");
  const [showAgentEditor, setShowAgentEditor] = useState(false);
  const [showLinkEditor, setShowLinkEditor] = useState(false);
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
        : state?.nodeCard?.room === roomId
          ? state.nodeCard
          : isDemo
            ? demoData.card
            : null;

  const links: NodeLink[] = useMemo(() => {
    if (edits.links != null) return edits.links;
    if (Array.isArray(fetchedLinks)) return fetchedLinks;
    const fromState = (state?.nodeLinks ?? []).filter((l) => l.from === roomId || l.to === roomId);
    if (fromState.length > 0) return fromState;
    return isDemo ? demoData.links : [];
  }, [demoData.links, edits.links, fetchedLinks, isDemo, roomId, state?.nodeLinks]);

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
        ? (fetchedTarget.huts.find((h) => h.machine === targetObj.machine)?.label ?? targetObj.machine)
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
  }, [demoData.outputs, isDemo, pinnedMsgs, roomMessages, sortMode, state?.issues, threads]);

  const availableAgents = useMemo(() => spaceAgents(state, mainRoom), [mainRoom, state]);
  const roster = useMemo(() => {
    if (fetchedScope?.agents?.length) return fetchedScope.agents;
    const r = roomRoster(room);
    return r;
  }, [fetchedScope?.agents, room]);

  const rosterSummary = useMemo(() => {
    if (roster.length > 0) {
      return roster.map((entry) => ({
        id: entry.agent,
        name: rosterName(entry, availableAgents),
        mode: entry.mode,
      }));
    }
    return isDemo ? demoData.agents : [];
  }, [availableAgents, demoData.agents, isDemo, roster]);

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
      pushToast({ title: "Could not save instructions", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
        pushToast({ title: "Could not pin file", description: err instanceof Error ? err.message : file.name, tone: "danger" });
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
      pushToast({ title: "Could not update workspace", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
      pushToast({ title: "Could not save memory", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
      pushToast({ title: "Could not forget memory", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
      pushToast({ title: "Could not save note", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
      pushToast({ title: "Could not link channel", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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

  return (
    <div data-testid="context-tab-view" className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-4">
        {/* 1. Instructions — ONE soft editable block */}
        <section
          data-testid="context-instructions"
          className="rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 px-3.5 py-3"
        >
          <div className="flex items-center justify-between gap-2">
            <h3 className="text-caption font-semibold text-[var(--eh-text)]">Instructions</h3>
            {!editingCard && (
              <button
                type="button"
                data-testid="context-instructions-edit"
                onClick={() => {
                  setCardDraft(card?.summary ?? "");
                  setEditingCard(true);
                }}
                className="text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
              >
                Edit
              </button>
            )}
          </div>
          {editingCard ? (
            <div className="mt-2 flex flex-col gap-2">
              <Textarea
                data-testid="context-instructions-input"
                value={cardDraft}
                onChange={(e) => setCardDraft(e.target.value)}
                rows={3}
                maxRows={6}
                placeholder="Keep responses concise and note channel conventions…"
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
            <p className="mt-1.5 text-list leading-relaxed text-[var(--eh-text-muted)]">
              {card?.summary || "Add instructions for agents in this channel…"}
            </p>
          )}
        </section>

        {/* 2. Pinned dropzone */}
        <section data-testid="context-pinned" className="space-y-2">
          <h3 className="text-caption font-medium text-[var(--eh-text-faint)]">Pinned</h3>
          <div
            data-testid="context-pin-dropzone"
            onDragOver={(e) => {
              e.preventDefault();
              if (!dragOverPin) setDragOverPin(true);
            }}
            onDragLeave={() => setDragOverPin(false)}
            onDrop={handlePinDrop}
            onClick={() => pinInputRef.current?.click()}
            role="button"
            tabIndex={0}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                pinInputRef.current?.click();
              }
            }}
            className={cn(
              "flex cursor-pointer items-center justify-center rounded-[var(--eh-radius-card)] border border-dashed px-4 py-5 text-center text-caption transition-colors",
              dragOverPin
                ? "border-[var(--eh-text)] bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
                : "border-[var(--eh-border)] text-[var(--eh-text-faint)] hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text-muted)]",
            )}
          >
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
            <span>Drag a file here to pin it</span>
          </div>

          {(pinnedUploads.length > 0 || messagePinnedFiles.length > 0) && (
            <div className="flex flex-col gap-0.5">
              {pinnedUploads.map((item) => (
                <div
                  key={item.id}
                  className="group flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-caption hover:bg-[var(--eh-hover)]"
                >
                  <button
                    type="button"
                    onClick={() => store.getState().openFileViewer(item.file, "modal")}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left text-[var(--eh-text)]"
                  >
                    <Icon name="pin" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                    <span className="truncate">{item.file.name}</span>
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
                    className="text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover:opacity-100 hover:text-[var(--eh-text)]"
                  >
                    <Icon name="x" className="h-3 w-3" aria-hidden="true" />
                  </button>
                </div>
              ))}
              {messagePinnedFiles.map((pin) => (
                <div
                  key={pin.id}
                  className="group flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-caption hover:bg-[var(--eh-hover)]"
                >
                  <button
                    type="button"
                    onClick={() => pin.file && store.getState().openFileViewer(pin.file, "modal")}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left text-[var(--eh-text)]"
                  >
                    <Icon name="pin" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                    <span className="truncate">{pin.file?.name ?? pin.text}</span>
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
                    className="text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover:opacity-100 hover:text-[var(--eh-text)]"
                  >
                    <Icon name="x" className="h-3 w-3" aria-hidden="true" />
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        {/* 3. Linked folder & Workspace — flat borderless row */}
        <section data-testid="context-workspace" className="border-t border-[var(--eh-border-subtle)] pt-4">
          <button
            type="button"
            data-testid="context-workspace-toggle"
            onClick={() => {
              setTargetFolder(workspaceMeta.folder);
              setEditingTarget((v) => !v);
            }}
            className="flex w-full items-start gap-2.5 rounded-[var(--eh-radius-row)] px-1 py-1.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
          >
            <Icon name="folder" className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <div className="flex items-baseline gap-2 truncate text-list">
                <span className="font-semibold text-[var(--eh-text)]">{workspaceMeta.folder}</span>
                <span className="truncate text-caption text-[var(--eh-text-muted)]">
                  {workspaceMeta.device} · {workspaceMeta.mode}
                </span>
              </div>
              <div className="mt-0.5 truncate text-caption text-[var(--eh-text-faint)]">
                {["Linked folder", workspaceMeta.spaceName, workspaceMeta.apps.length > 0 ? workspaceMeta.apps.join(", ") : null]
                  .filter(Boolean)
                  .join(" · ")}
              </div>
            </div>
          </button>

          {editingTarget && (
            <div data-testid="context-workspace-editor" className="mt-2 flex flex-col gap-2 pl-6">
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

        {/* 4. Memory — flat borderless facts + hover Forget + inline + Remember + collapsible Agent notes */}
        <section data-testid="context-memory" className="space-y-2 border-t border-[var(--eh-border-subtle)] pt-4">
          <div className="flex items-center justify-between gap-2">
            <h3 className="text-caption font-medium text-[var(--eh-text-faint)]">Memory</h3>
            <button
              type="button"
              data-testid="context-remember-toggle"
              onClick={() => setAddingFact((v) => !v)}
              className="text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              + Remember
            </button>
          </div>

          {addingFact && (
            <div data-testid="context-remember-form" className="flex items-center gap-1.5 py-1">
              <Input
                data-testid="context-remember-input"
                value={factDraft}
                onChange={(e) => setFactDraft(e.target.value)}
                placeholder="Remember a preference or decision…"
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
            <p className="text-caption text-[var(--eh-text-faint)]">No saved memories yet.</p>
          ) : (
            <div className="flex flex-col gap-2.5">
              {facts.map((fact) => (
                <div key={fact.id} data-testid={`context-fact-${fact.id}`} className="group flex flex-col gap-0.5">
                  <div className="text-list leading-snug text-[var(--eh-text)]">{fact.text}</div>
                  <div className="flex items-center justify-between gap-2 text-caption text-[var(--eh-text-faint)]">
                    <span className="truncate">{fact.source}</span>
                    <button
                      type="button"
                      data-testid={`context-forget-${fact.id}`}
                      disabled={forgettingId === fact.id}
                      onClick={() => {
                        handleForgetFact(fact).catch(() => undefined);
                      }}
                      className="shrink-0 text-[var(--eh-text-muted)] opacity-0 transition-opacity group-hover:opacity-100 focus:opacity-100 hover:text-[var(--eh-text)]"
                    >
                      Forget
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {/* Collapsible Agent notes */}
          <div className="pt-1">
            <button
              type="button"
              data-testid="context-agent-notes-toggle"
              aria-expanded={notesExpanded}
              onClick={() => setNotesExpanded((v) => !v)}
              className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              <Icon name={notesExpanded ? "chevron-down" : "chevron-right"} className="h-3 w-3 shrink-0" aria-hidden="true" />
              <span>Agent notes · {notes.length}</span>
            </button>

            {notesExpanded && (
              <div data-testid="context-agent-notes-list" className="mt-2 flex flex-col gap-2 pl-4">
                {notes.map((n) => (
                  <div key={n.uid} className="flex flex-col gap-0.5 text-caption">
                    <span className="text-[var(--eh-text-muted)]">{n.text}</span>
                    <span className="text-micro text-[var(--eh-text-faint)]">{formatRelativeAgo(n.updated || n.at)}</span>
                  </div>
                ))}
                <div className="flex items-center gap-1.5 pt-1">
                  <Input
                    data-testid="context-add-note-input"
                    value={noteDraft}
                    onChange={(e) => setNoteDraft(e.target.value)}
                    placeholder="Add note…"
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

        {/* 5. Files & outputs — flat borderless rows */}
        <section data-testid="context-files" className="space-y-2 border-t border-[var(--eh-border-subtle)] pt-4">
          <div className="flex items-center justify-between gap-2">
            <h3 className="text-caption font-medium text-[var(--eh-text-faint)]">Files &amp; outputs</h3>
            <button
              type="button"
              data-testid="context-files-sort"
              onClick={() => setSortMode((prev) => (prev === "edited" ? "name" : "edited"))}
              className="text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              {sortMode === "edited" ? "Edited ↓" : "Name ↓"}
            </button>
          </div>

          {outputs.length === 0 ? (
            <p className="text-caption text-[var(--eh-text-faint)]">No files or outputs yet.</p>
          ) : (
            <div className="flex flex-col gap-0.5">
              {outputs.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  data-testid={`context-output-${item.id}`}
                  onClick={() => handleOpenOutput(item)}
                  className="flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-1.5 py-1.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <Icon name={outputIcon(item.kind)} className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                    <span className="truncate text-list text-[var(--eh-text)]">{item.title}</span>
                  </span>
                  {item.timeLabel && <span className="shrink-0 text-micro tabular-nums text-[var(--eh-text-faint)]">{item.timeLabel}</span>}
                </button>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* 6. Quiet bottom strip: Agents & Linked */}
      <footer className="shrink-0 space-y-1.5 border-t border-[var(--eh-border-subtle)] px-4 py-3 text-caption">
        <div data-testid="context-agents-row" className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <span className="w-12 shrink-0 text-[var(--eh-text-faint)]">Agents</span>
            <span className="flex min-w-0 items-center gap-1.5 truncate text-[var(--eh-text)]">
              {rosterSummary.length === 0 ? (
                <span className="text-[var(--eh-text-faint)]">Default assistant</span>
              ) : (
                rosterSummary.map((ag, idx) => (
                  <span key={ag.id} className="inline-flex shrink-0 items-center gap-1">
                    {idx > 0 && (
                      <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                        ·
                      </span>
                    )}
                    {ag.mode === "active" && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />}
                    <span className={ag.mode === "active" ? "font-medium text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]"}>
                      {ag.name}
                      {ag.mode !== "active" ? ` (${ag.mode})` : ""}
                    </span>
                  </span>
                ))
              )}
            </span>
          </div>
          <button
            type="button"
            data-testid="context-agents-add"
            onClick={() => setShowAgentEditor((v) => !v)}
            className="shrink-0 text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
          >
            + Add
          </button>
        </div>

        {showAgentEditor && (
          <div className="flex flex-wrap gap-1.5 pl-14 pt-0.5">
            {eligibility.members.length === 0 ? (
              <span className="text-micro text-[var(--eh-text-faint)]">All space agents are already added.</span>
            ) : (
              eligibility.members.map((ag) => (
                <Button key={ag.id} size="sm" variant="secondary" onClick={() => handleAddAgent(ag.id)}>
                  {ag.name}
                </Button>
              ))
            )}
          </div>
        )}

        <div data-testid="context-linked-row" className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <span className="w-12 shrink-0 text-[var(--eh-text-faint)]">Linked</span>
            <span className="truncate text-[var(--eh-text-muted)]">
              {links.length === 0
                ? "No linked channels"
                : links.map((l, idx) => (
                    <button
                      key={l.id}
                      type="button"
                      onClick={() => store.getState().navigate({ kind: "room", roomId: l.peer })}
                      className="inline hover:text-[var(--eh-text)]"
                    >
                      {idx > 0 ? " · " : ""}
                      {l.note || `${l.direction === "incoming" ? "Reads from" : "Links to"} #${l.peerName}`}
                    </button>
                  ))}
            </span>
          </div>
          {peerRooms.length > 0 && (
            <button
              type="button"
              data-testid="context-link-add"
              onClick={() => setShowLinkEditor((v) => !v)}
              className="shrink-0 text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              + Link
            </button>
          )}
        </div>

        {showLinkEditor && peerRooms.length > 0 && (
          <div className="flex items-center gap-1.5 pl-14 pt-0.5">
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
              onChange={(e) => setLinkKind(e.target.value as LinkKind)}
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
      </footer>
    </div>
  );
}
