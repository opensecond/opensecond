import { useEffect, useMemo, useState } from "react";
import type { LinkKind, NodeCard, NodeLink } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, CardHeader, CardTitle, Chip, Icon, Input, Textarea, cn, useToast } from "@/design-system/index.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const CARD_MAX_CHARS = 1500;

function directionArrow(dir: NodeLink["direction"]): string {
  if (dir === "outgoing") return "→";
  if (dir === "incoming") return "←";
  return "↔";
}

export interface NodeContextPanelProps {
  roomId: number;
  compact?: boolean;
  initialCard?: NodeCard | null;
  initialLinks?: NodeLink[] | null;
}

/** Shared ADR 0038 Node Card + Sideways Links editor used by NodeDetailsView and ThreadPane. */
export function NodeContextPanel({ roomId, compact = false, initialCard, initialLinks }: NodeContextPanelProps) {
  const store = useWorkspaceStoreApi();
  const phaseClient = usePhase3Client();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const storeCard = state?.nodeCard && state.nodeCard.room === roomId ? state.nodeCard : null;
  const storeLinks = useMemo(
    () => (state?.nodeLinks ?? []).filter((l) => l.from === roomId || l.to === roomId),
    [state?.nodeLinks, roomId],
  );

  const [fetchedCard, setFetchedCard] = useState<NodeCard | null | undefined>(initialCard);
  const [fetchedLinks, setFetchedLinks] = useState<NodeLink[] | null | undefined>(initialLinks);
  const [summary, setSummary] = useState((initialCard ?? storeCard)?.summary ?? "");
  const [editingCard, setEditingCard] = useState(!compact);
  const [showAddLink, setShowAddLink] = useState(!compact);
  const [savingCard, setSavingCard] = useState(false);
  const [busyLink, setBusyLink] = useState(false);
  const [selectedTarget, setSelectedTarget] = useState<number | null>(null);
  const [linkKind, setLinkKind] = useState<LinkKind>("depends_on");
  const [linkNote, setLinkNote] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  const activeCard = fetchedCard !== undefined ? fetchedCard : storeCard;
  const links = useMemo(
    () => (Array.isArray(fetchedLinks) ? fetchedLinks : storeLinks).filter((l) => l.from === roomId || l.to === roomId),
    [fetchedLinks, roomId, storeLinks],
  );

  useEffect(() => {
    if (initialCard !== undefined) setFetchedCard(initialCard);
    if (initialLinks !== undefined) setFetchedLinks(initialLinks);
  }, [initialCard, initialLinks]);

  useEffect(() => {
    setSummary(activeCard?.summary ?? "");
  }, [roomId, activeCard?.summary]);

  useEffect(() => {
    const client = store.getState().getClient() ?? phaseClient;
    if (!client || connectionMode === "preview") return;
    let cancelled = false;
    setProblem(null);
    Promise.all([client.roomCard(roomId), client.roomLinks(roomId)])
      .then(([cardRes, linksRes]) => {
        if (cancelled) return;
        const nextCard = cardRes?.card && typeof cardRes.card.summary === "string" ? cardRes.card : null;
        const nextLinks = Array.isArray(linksRes?.links) ? linksRes.links : [];
        setFetchedCard(nextCard);
        setFetchedLinks(nextLinks);
        setSummary(nextCard?.summary ?? "");
        if (!compact || store.getState().activeRoom === roomId) {
          store.setState((prev) => (prev.state ? { state: { ...prev.state, nodeCard: nextCard, nodeLinks: nextLinks } } : prev));
        }
      })
      .catch((err) => {
        if (!cancelled) setProblem(err instanceof Error ? err.message : "Could not load node details");
      });
    return () => {
      cancelled = true;
    };
  }, [compact, connectionMode, phaseClient, roomId, store]);

  const targets = useMemo(() => (state?.rooms ?? []).filter((r) => r.id !== roomId && r.active).slice(0, 8), [state?.rooms, roomId]);
  const effectiveTarget = selectedTarget ?? targets[0]?.id ?? null;
  const charCount = summary.length;
  const trimmedCard = summary.trim();

  const syncStore = (patch: { card?: NodeCard | null; links?: NodeLink[] }) => {
    if (!compact || store.getState().activeRoom === roomId) {
      store.setState((prev) =>
        prev.state
          ? {
              state: {
                ...prev.state,
                ...(patch.card !== undefined ? { nodeCard: patch.card } : {}),
                ...(patch.links !== undefined ? { nodeLinks: patch.links } : {}),
              },
            }
          : prev,
      );
    }
  };

  const saveCard = async () => {
    if (!trimmedCard) {
      setProblem("Card summary cannot be empty.");
      return;
    }
    if (charCount > CARD_MAX_CHARS) {
      setProblem("Card summary exceeds 1500 characters.");
      return;
    }
    setProblem(null);
    setSavingCard(true);
    try {
      const client = store.getState().getClient() ?? phaseClient;
      const updated: NodeCard =
        !client || connectionMode === "preview"
          ? { room: roomId, summary: trimmedCard, updatedAt: new Date().toISOString() }
          : await client.setRoomCard(roomId, { summary: trimmedCard });
      setFetchedCard(updated);
      syncStore({ card: updated });
      if (client && connectionMode !== "preview" && !compact) {
        await store.getState().refreshRoomState(roomId);
      }
      if (compact) setEditingCard(false);
      pushToast({ title: "Saved node card", tone: "success" });
    } catch (err) {
      setProblem(err instanceof Error ? err.message : "Failed to save node card");
    } finally {
      setSavingCard(false);
    }
  };

  const addLink = async () => {
    if (!effectiveTarget) return;
    setProblem(null);
    setBusyLink(true);
    try {
      const client = store.getState().getClient() ?? phaseClient;
      const targetName = targets.find((t) => t.id === effectiveTarget)?.name ?? `Room #${effectiveTarget}`;
      const created: NodeLink =
        !client || connectionMode === "preview"
          ? {
              id: Date.now(),
              from: roomId,
              to: effectiveTarget,
              peer: effectiveTarget,
              peerName: targetName,
              kind: linkKind,
              direction: "outgoing",
              note: linkNote.trim() || null,
              createdAt: new Date().toISOString(),
              updatedAt: new Date().toISOString(),
            }
          : (
              await client.setRoomLink(roomId, {
                to: effectiveTarget,
                kind: linkKind,
                ...(linkNote.trim() ? { note: linkNote.trim() } : {}),
              })
            ).link;
      const nextLinks = [...links.filter((l) => l.id !== created.id), created];
      setFetchedLinks(nextLinks);
      syncStore({ links: nextLinks });
      if (client && connectionMode !== "preview" && !compact) {
        await store.getState().refreshRoomState(roomId);
      }
      setLinkNote("");
      if (compact) setShowAddLink(false);
    } catch (err) {
      setProblem(err instanceof Error ? err.message : "Failed to create link");
    } finally {
      setBusyLink(false);
    }
  };

  const dropLink = async (linkId: number) => {
    setProblem(null);
    setBusyLink(true);
    try {
      const client = store.getState().getClient() ?? phaseClient;
      if (client && connectionMode !== "preview") {
        await client.dropRoomLink(roomId, linkId);
        if (!compact) await store.getState().refreshRoomState(roomId);
      }
      const nextLinks = links.filter((l) => l.id !== linkId);
      setFetchedLinks(nextLinks);
      syncStore({ links: nextLinks });
    } catch (err) {
      setProblem(err instanceof Error ? err.message : "Failed to remove link");
    } finally {
      setBusyLink(false);
    }
  };

  const openPeer = (link: NodeLink) => {
    if (typeof link.peerTask === "number") {
      openThreadInPane(store, { kind: "task", taskId: link.peerTask });
    } else {
      store.getState().selectRoom(link.peer);
    }
  };

  return (
    <div data-testid={compact ? "task-node-context" : undefined} className="flex flex-col gap-3">
      {problem && (
        <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]">
          {problem}
        </div>
      )}

      <Card>
        <CardHeader>
          <CardTitle>Node card</CardTitle>
          <div className="flex items-center gap-2">
            <span
              className={cn(
                "font-mono text-caption tabular-nums",
                charCount > CARD_MAX_CHARS ? "text-[var(--eh-danger)]" : "text-[var(--eh-text-faint)]",
              )}
            >
              {charCount} / {CARD_MAX_CHARS}
            </span>
            {compact && !editingCard && (
              <Button size="sm" variant="ghost" onClick={() => setEditingCard(true)}>
                {activeCard?.summary ? "Edit card" : "Add card"}
              </Button>
            )}
          </div>
        </CardHeader>
        <CardBody className="flex flex-col gap-2.5">
          {!editingCard && compact ? (
            <p className="whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text-muted)]">
              {activeCard?.summary || "No node summary card yet."}
            </p>
          ) : (
            <>
              <Textarea
                rows={compact ? 3 : 4}
                maxRows={8}
                value={summary}
                onChange={(e) => setSummary(e.target.value)}
                placeholder="Distill goal, current state, key decisions, and promised interfaces…"
              />
              <div className="flex items-center justify-between gap-2">
                <span className="text-caption text-[var(--eh-text-muted)]">Shared across ancestors and sideways links.</span>
                <div className="flex items-center gap-1.5">
                  {compact && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        setSummary(activeCard?.summary ?? "");
                        setEditingCard(false);
                      }}
                    >
                      Cancel
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="primary"
                    loading={savingCard}
                    disabled={savingCard || !trimmedCard || charCount > CARD_MAX_CHARS}
                    onClick={() => {
                      saveCard().catch(() => undefined);
                    }}
                  >
                    {savingCard ? "Saving…" : "Save card"}
                  </Button>
                </div>
              </div>
            </>
          )}
        </CardBody>
      </Card>

      <Card>
        <CardHeader>
          <div className="flex items-center gap-2">
            <CardTitle>Sideways links</CardTitle>
            <Badge tone="neutral">{links.length}</Badge>
          </div>
          {compact && targets.length > 0 && (
            <Button size="sm" variant="ghost" onClick={() => setShowAddLink((v) => !v)}>
              {showAddLink ? "Done" : "Add link"}
            </Button>
          )}
        </CardHeader>
        <CardBody className="flex flex-col gap-2.5">
          {links.length === 0 ? (
            <p className="text-caption text-[var(--eh-text-muted)]">No sideways links yet.</p>
          ) : (
            <div className="flex flex-col gap-1.5">
              {links.map((link) => (
                <div
                  key={link.id}
                  data-testid={`node-link-${link.id}`}
                  className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2"
                >
                  <button type="button" onClick={() => openPeer(link)} className="flex min-w-0 flex-1 items-center gap-2.5 text-left">
                    <Badge tone="accent" variant="soft">
                      {link.kind} {directionArrow(link.direction)}
                    </Badge>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-list font-medium text-[var(--eh-text)]">{link.peerName}</div>
                      {link.note && <div className="truncate text-caption text-[var(--eh-text-muted)]">{link.note}</div>}
                    </div>
                    <Icon name="arrow-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />
                  </button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busyLink}
                    aria-label={`Remove link to ${link.peerName}`}
                    iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      dropLink(link.id).catch(() => undefined);
                    }}
                  />
                </div>
              ))}
            </div>
          )}

          {showAddLink && targets.length > 0 && (
            <div className="flex flex-col gap-2.5 border-t border-[var(--eh-border-subtle)] pt-3">
              <div className="text-caption font-semibold text-[var(--eh-text)]">Add sideways link</div>
              <div className="flex flex-wrap gap-1.5">
                {targets.map((t) => (
                  <Chip key={t.id} label={t.name} selected={effectiveTarget === t.id} onClick={() => setSelectedTarget(t.id)} />
                ))}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {(
                  [
                    { id: "depends_on", label: "Depends on" },
                    { id: "informs", label: "Informs" },
                    { id: "relates_to", label: "Relates to" },
                  ] as const
                ).map((k) => (
                  <Chip
                    key={k.id}
                    label={k.label}
                    leading={<Icon name="arrow-left-right" className="h-3 w-3" />}
                    selected={linkKind === k.id}
                    onClick={() => setLinkKind(k.id)}
                  />
                ))}
              </div>
              <div className="flex items-center gap-2">
                <Input
                  value={linkNote}
                  onChange={(e) => setLinkNote(e.target.value)}
                  placeholder="Optional link note (e.g. schema handoff)"
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addLink().catch(() => undefined);
                    }
                  }}
                />
                <Button
                  size="md"
                  variant="secondary"
                  disabled={busyLink || !effectiveTarget}
                  iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    addLink().catch(() => undefined);
                  }}
                >
                  Link node
                </Button>
              </div>
            </div>
          )}
        </CardBody>
      </Card>
    </div>
  );
}
