import { useEffect, useMemo, useState } from "react";
import type { Fact, Issue } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  CardHeader,
  CardTitle,
  EmptyState,
  Input,
  ListRow,
  Switch,
  Textarea,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { PREVIEW_FACTS } from "@/features/phase4PreviewData.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0]!.slice(0, 2).toUpperCase();
  return `${parts[0]![0] ?? ""}${parts[parts.length - 1]![0] ?? ""}`.toUpperCase();
}

function formatDay(iso: string | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

export interface PeoplePageProps {
  initialPersonId?: string;
}

/** Searchable people directory & detail panel with 'now' card, important toggle, linked chats, notes/facts, and related tasks. */
export function PeoplePage({ initialPersonId }: PeoplePageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const isPreview = connectionMode === "preview";
  const [facts, setFacts] = useState<Fact[]>(() => (isPreview ? [...PREVIEW_FACTS.facts] : []));
  const [loadingFacts, setLoadingFacts] = useState(false);
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(initialPersonId ?? null);
  const [relatedTasks, setRelatedTasks] = useState<Issue[]>([]);
  const [loadingTasks, setLoadingTasks] = useState(false);
  const [editingNote, setEditingNote] = useState(false);
  const [noteDraft, setNoteDraft] = useState("");
  const [nowDraft, setNowDraft] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (initialPersonId) setSelectedId(initialPersonId);
  }, [initialPersonId]);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setFacts(isPreview ? [...PREVIEW_FACTS.facts] : []);
      return;
    }
    const controller = new AbortController();
    setLoadingFacts(true);
    client
      .getFacts(controller.signal)
      .then((page) => setFacts(page.facts))
      .catch(() => undefined)
      .finally(() => setLoadingFacts(false));
    return () => controller.abort();
  }, [isPreview, store]);

  const people = useMemo(() => {
    const list = facts.filter((f) => f.category.toLowerCase() === "people");
    const q = search.trim().toLowerCase();
    return list
      .filter((p) => !q || p.title.toLowerCase().includes(q) || p.text.toLowerCase().includes(q) || (p.now ?? "").toLowerCase().includes(q))
      .sort((a, b) => Number(Boolean(b.important)) - Number(Boolean(a.important)) || a.title.localeCompare(b.title));
  }, [facts, search]);

  const selected = useMemo(() => {
    if (selectedId) {
      const exact = people.find((p) => p.id === selectedId || p.title.toLowerCase() === selectedId.toLowerCase());
      if (exact) return exact;
    }
    return people[0] ?? null;
  }, [people, selectedId]);

  useEffect(() => {
    if (!selected) {
      setRelatedTasks([]);
      return;
    }
    setEditingNote(false);
    setNoteDraft(selected.text);
    setNowDraft(selected.now ?? "");

    const firstWord = selected.title.trim().split(/\s+/)[0] ?? selected.title;
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      const localMatches = (state?.issues ?? []).filter(
        (t) =>
          t.title.toLowerCase().includes(firstWord.toLowerCase()) ||
          (t.project ?? "").toLowerCase() === (selected.project ?? "").toLowerCase(),
      );
      setRelatedTasks(localMatches);
      return;
    }

    setLoadingTasks(true);
    client
      .listTasks({ q: firstWord, limit: 20 })
      .then(setRelatedTasks)
      .catch(() => setRelatedTasks([]))
      .finally(() => setLoadingTasks(false));
  }, [selected, connectionMode, state?.issues, store]);

  const toggleImportant = async (person: Fact, important: boolean) => {
    setFacts((prev) => prev.map((f) => (f.id === person.id ? { ...f, important } : f)));
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({
        title: important ? `Wake Ember immediately when ${person.title} writes` : `Normal notifications for ${person.title}`,
        tone: "info",
      });
      return;
    }
    try {
      await client.applySettings({ personSet: { id: person.id, important } });
      pushToast({ title: "Updated contact priority", tone: "success" });
    } catch (err) {
      setFacts((prev) => prev.map((f) => (f.id === person.id ? { ...f, important: !important } : f)));
      pushToast({ title: "Update failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const savePersonNotes = async (person: Fact) => {
    const cleanText = noteDraft.trim();
    const cleanNow = nowDraft.trim();
    if (!cleanText && !cleanNow) return;
    setSaving(true);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        setFacts((prev) =>
          prev.map((f) =>
            f.id === person.id
              ? {
                  ...f,
                  text: cleanText || f.text,
                  now: cleanNow || undefined,
                  nowAt: cleanNow ? new Date().toISOString() : f.nowAt,
                  updated: new Date().toISOString(),
                }
              : f,
          ),
        );
      } else {
        const mergedText = cleanNow && !person.now ? `${cleanText || person.text}` : cleanText || person.text;
        await client.applySettings({
          factSet: {
            id: person.id,
            category: person.category,
            title: person.title,
            text: mergedText,
            project: person.project ?? null,
          },
        });
        const refreshed = await client.getFacts();
        setFacts(
          refreshed.facts.map((f) => (f.id === person.id && cleanNow ? { ...f, now: cleanNow, nowAt: new Date().toISOString() } : f)),
        );
      }
      setEditingNote(false);
      pushToast({ title: `Saved notes for ${person.title}`, tone: "success" });
    } catch (err) {
      pushToast({ title: "Failed to save note", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  const jumpToChat = (chatName: string) => {
    const match = (state?.rooms ?? []).find((r) => r.name.toLowerCase() === chatName.toLowerCase());
    if (match) {
      store.getState().selectRoom(match.id);
    } else {
      const room = store.getState().activeRoom;
      store.getState().setDraft(room, `Re ${selected?.title ?? "contact"} (${chatName}): `);
      store.getState().selectRoom(room);
    }
  };

  return (
    <div data-testid="people-page" className="flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-bg)]">
      {/* Directory Column */}
      <div className="flex w-[280px] shrink-0 flex-col border-r border-[var(--eh-border)] bg-[var(--eh-bg)]">
        <div className="flex flex-col gap-2.5 border-b border-[var(--eh-border-subtle)] p-3.5">
          <div className="flex items-center justify-between">
            <h1 className="text-body font-bold tracking-[-0.02em] text-[var(--eh-text)]">People</h1>
            <Badge tone="neutral">{people.length}</Badge>
          </div>
          <Input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            onClear={() => setSearch("")}
            placeholder="Search people or context…"
            inputSize="sm"
            leading={<Icon name="search" className="h-3.5 w-3.5" />}
          />
        </div>

        <div className="flex flex-1 flex-col gap-1 overflow-y-auto p-2">
          {loadingFacts && people.length === 0 ? (
            <div className="p-3 text-caption text-[var(--eh-text-muted)]">Loading people…</div>
          ) : people.length === 0 ? (
            <div className="p-3 text-caption text-[var(--eh-text-muted)]">No matching people found.</div>
          ) : (
            people.map((person) => (
              <ListRow
                key={person.id}
                selected={selected?.id === person.id}
                title={person.title}
                subtitle={person.now ?? person.text}
                leading={
                  <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--eh-selected-bg)] text-micro font-semibold text-[var(--eh-text)]">
                    {initials(person.title)}
                  </div>
                }
                trailing={person.important ? <Icon name="bell" className="h-3.5 w-3.5 text-[var(--eh-warn)]" /> : undefined}
                onClick={() => setSelectedId(person.id)}
              />
            ))
          )}
        </div>
      </div>

      {/* Detail Panel */}
      <div className="flex-1 overflow-y-auto px-6 py-5">
        {!selected ? (
          <EmptyState
            icon={<Icon name="users" className="h-5 w-5 text-[var(--eh-text)]" />}
            title="Select a person"
            description="Choose someone from the directory to view their 'Now' card, linked chats, and remembered facts."
          />
        ) : (
          <div className="mx-auto flex w-full max-w-column flex-col gap-5">
            <div className="flex flex-wrap items-start justify-between gap-4 border-b border-[var(--eh-border-subtle)] pb-4">
              <div className="flex items-center gap-3.5">
                <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-full bg-[var(--eh-selected-bg)] text-chat font-semibold text-[var(--eh-text)]">
                  {initials(selected.title)}
                </div>
                <div>
                  <div className="flex items-center gap-2">
                    <h2 className="text-section-title font-semibold tracking-[-0.02em] text-[var(--eh-text)]">{selected.title}</h2>
                    {selected.important && (
                      <Badge tone="warn" variant="soft">
                        <Icon name="bell" className="mr-1 h-3 w-3" />
                        Wakes Ember
                      </Badge>
                    )}
                  </div>
                  <div className="text-caption text-[var(--eh-text-muted)]">
                    {selected.source} · Updated {formatDay(selected.updated)}
                    {selected.project ? ` · ${selected.project}` : ""}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  iconLeft={<Icon name="edit" className="h-3.5 w-3.5" />}
                  onClick={() => setEditingNote((v) => !v)}
                >
                  {editingNote ? "Cancel" : "Edit note"}
                </Button>
              </div>
            </div>

            {/* Now Card */}
            {(selected.now || editingNote) && (
              <Card className="border-[var(--eh-info)]/30 bg-[var(--eh-info-soft)]">
                <CardBody className="flex items-start gap-3 py-3">
                  <Icon name="sparkles" className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-info-text)]" />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-info-text)]">
                      <span>Now</span>
                      {selected.nowAt && <span className="font-normal">{formatDay(selected.nowAt)}</span>}
                    </div>
                    {editingNote ? (
                      <Input
                        value={nowDraft}
                        onChange={(e) => setNowDraft(e.target.value)}
                        placeholder="What's going on for them right now…"
                        className="mt-1.5"
                      />
                    ) : (
                      <p className="mt-0.5 text-list font-medium text-[var(--eh-text)]">{selected.now}</p>
                    )}
                  </div>
                </CardBody>
              </Card>
            )}

            {/* Important Toggle */}
            <Card>
              <CardBody className="py-3">
                <Switch
                  checked={Boolean(selected.important)}
                  onCheckedChange={(checked) => {
                    toggleImportant(selected, checked).catch(() => undefined);
                  }}
                  label="Their messages wake Ember at once"
                  description="Bypass quiet digests whenever an inbound message arrives from this contact."
                />
              </CardBody>
            </Card>

            {/* Remembered Notes & Facts */}
            <Card>
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <Icon name="user" className="h-4 w-4 text-[var(--eh-text-muted)]" />
                  <span>Notes &amp; Context</span>
                </CardTitle>
              </CardHeader>
              <CardBody className="flex flex-col gap-3">
                {editingNote ? (
                  <>
                    <Textarea rows={4} value={noteDraft} onChange={(e) => setNoteDraft(e.target.value)} />
                    <div className="flex justify-end gap-2">
                      <Button size="sm" variant="ghost" onClick={() => setEditingNote(false)}>
                        Cancel
                      </Button>
                      <Button
                        size="sm"
                        variant="primary"
                        loading={saving}
                        disabled={!noteDraft.trim()}
                        onClick={() => {
                          savePersonNotes(selected).catch(() => undefined);
                        }}
                      >
                        Save notes
                      </Button>
                    </div>
                  </>
                ) : (
                  <p className="whitespace-pre-wrap text-list leading-relaxed text-[var(--eh-text)]">{selected.text}</p>
                )}
              </CardBody>
            </Card>

            {/* Linked Chats */}
            {selected.chats && selected.chats.length > 0 && (
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-2">
                    <Icon name="message" className="h-4 w-4 text-[var(--eh-text-muted)]" />
                    <span>Linked chats</span>
                  </CardTitle>
                </CardHeader>
                <CardBody className="flex flex-wrap gap-2">
                  {selected.chats.map((chatName) => (
                    <Button
                      key={chatName}
                      size="sm"
                      variant="secondary"
                      iconLeft={<Icon name="message" className="h-3.5 w-3.5" />}
                      onClick={() => jumpToChat(chatName)}
                    >
                      {chatName}
                    </Button>
                  ))}
                </CardBody>
              </Card>
            )}

            {/* Tasks that name them */}
            <Card>
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <Icon name="check-square" className="h-4 w-4 text-[var(--eh-text-muted)]" />
                  <span>Tasks that name them</span>
                </CardTitle>
              </CardHeader>
              <CardBody>
                {loadingTasks ? (
                  <p className="text-caption text-[var(--eh-text-muted)]">Looking…</p>
                ) : relatedTasks.length === 0 ? (
                  <p className="text-caption text-[var(--eh-text-muted)]">No task names them.</p>
                ) : (
                  <div className="flex flex-col gap-1">
                    {relatedTasks.map((task) => (
                      <button
                        key={task.id}
                        type="button"
                        onClick={() => store.getState().navigate({ kind: "task", taskId: task.id })}
                        className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2.5 py-2 text-left hover:bg-[var(--eh-hover)]"
                      >
                        <div className="min-w-0">
                          <div className="truncate text-list font-medium text-[var(--eh-text)]">{task.title}</div>
                          <div className="text-caption text-[var(--eh-text-muted)]">
                            {task.key} · {task.project ?? task.status}
                          </div>
                        </div>
                        <Badge tone="neutral">{task.status}</Badge>
                      </button>
                    ))}
                  </div>
                )}
              </CardBody>
            </Card>
          </div>
        )}
      </div>
    </div>
  );
}
