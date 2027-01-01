import { useEffect, useMemo, useState, useSyncExternalStore, type ReactNode } from "react";
import type { Fact, ThreadSummary } from "@/api/types.ts";
import { CastTile, EmptyState, Icon, Input, Textarea, useToast } from "@/design-system/index.ts";
import { WorkHeader, type WorkHeaderTabOption } from "@/design-system/primitives/WorkHeader.tsx";
import { WarmButton, WarmLabel, WarmPage, WarmSearchField, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { tryThreadRoute } from "@/features/chat/sidebar/sendToThread.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { isMemoryPluginEnabled, MEMORY_PAGE_ROUTE_ID, navigateToMemoryRoute } from "@/plugins/memory/memoryRouteIds.ts";
import { isTasksPluginEnabled, navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { W3_DEMO_MAYA, W3_DEMO_PEOPLE, W3_DEMO_PEOPLE_COUNT } from "./peopleDemo.ts";
import "./people.css";

interface RelatedThreadLink {
  key: string;
  title: string;
  taskId?: number;
  threadRoomId?: number;
  channelId?: number;
}
import { useWarmDemo } from "@/state/warmDemo.ts";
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

/** People (W3.2): everyone OpenSecond knows, and for the open one what it remembers, your time together and what is going on now. */
export function PeoplePage({ initialPersonId }: PeoplePageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const isPreview = connectionMode === "preview";
  const demo = useWarmDemo();
  const [facts, setFacts] = useState<Fact[]>(() => (isPreview ? [...PREVIEW_FACTS.facts] : []));
  const [loadingFacts, setLoadingFacts] = useState(false);
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(initialPersonId ?? null);
  const [relatedTasks, setRelatedTasks] = useState<RelatedThreadLink[]>([]);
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

  const peopleCount = useMemo(() => facts.filter((f) => f.category.toLowerCase() === "people").length, [facts]);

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
      const localMatches = (state?.issues ?? [])
        .filter(
          (t) =>
            t.title.toLowerCase().includes(firstWord.toLowerCase()) ||
            (t.project ?? "").toLowerCase() === (selected.project ?? "").toLowerCase(),
        )
        .map((t): RelatedThreadLink => ({
          key: `task:${t.id}`,
          title: t.title,
          taskId: t.id,
          ...(t.threadRoom != null ? { threadRoomId: t.threadRoom } : {}),
          ...(t.channelId != null ? { channelId: t.channelId } : {}),
        }));
      setRelatedTasks(localMatches);
      return undefined;
    }

    let cancelled = false;
    setLoadingTasks(true);
    tryThreadRoute(
      "list",
      client.listThreads &&
        (() =>
          client.listThreads({ q: firstWord, limit: 20 }).then((page) =>
            (Array.isArray(page?.threads) ? page.threads : []).map((th: ThreadSummary): RelatedThreadLink => ({
              key: `thread:${th.id}`,
              title: th.title,
              threadRoomId: th.id,
              channelId: th.channelId,
              ...(th.work?.taskId != null ? { taskId: th.work.taskId } : {}),
            })),
          )),
      () =>
        client
          .listTasks({ q: firstWord, limit: 20 })
          .then((tasks) => tasks.map((t): RelatedThreadLink => ({ key: `task:${t.id}`, title: t.title, taskId: t.id }))),
    )
      .then((items) => {
        if (!cancelled) setRelatedTasks(items);
      })
      .catch(() => {
        if (!cancelled) setRelatedTasks([]);
      })
      .finally(() => {
        if (!cancelled) setLoadingTasks(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selected, connectionMode, state?.issues, store]);

  const toggleImportant = async (person: Fact, important: boolean) => {
    setFacts((prev) => prev.map((f) => (f.id === person.id ? { ...f, important } : f)));
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({
        title: important ? `OpenSecond wakes at once when ${person.title} writes` : `Normal notifications for ${person.title}`,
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

  const openChat = () => {
    const first = selected?.chats?.[0];
    if (first) jumpToChat(first);
    else {
      const room = store.getState().activeRoom;
      store.getState().setDraft(room, `About ${selected?.title ?? "them"}: `);
      store.getState().selectRoom(room);
    }
  };

  const addPerson = () => {
    store.getState().setDraft(1, "Remember a new person: ");
    store.getState().selectRoom(1);
  };

  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const { tasksEnabled, memoryEnabled } = useMemo(() => {
    void kernelVersion;
    return { tasksEnabled: isTasksPluginEnabled(), memoryEnabled: isMemoryPluginEnabled() };
  }, [kernelVersion]);
  const workTabs: WorkHeaderTabOption<"goals" | "people" | "review" | "memory">[] = [
    ...(tasksEnabled ? [{ id: "goals" as const, label: "Goals" }] : []),
    { id: "people", label: "People" },
    ...(tasksEnabled ? [{ id: "review" as const, label: "Review" }] : []),
    ...(memoryEnabled ? [{ id: "memory" as const, label: "Memory" }] : []),
  ];

  const header = (
    <WorkHeader
      active="people"
      tabs={workTabs}
      onTabChange={(tab) => {
        if (tab === "memory") navigateToMemoryRoute(store.getState().navigate, MEMORY_PAGE_ROUTE_ID);
        else if (tab === "goals") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.goals);
        else if (tab === "review") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.weekly);
      }}
      trailing={<SunMoonToggle />}
      action={
        <WarmButton
          size="sm"
          data-testid="people-add"
          icon={<Icon name="plus" aria-hidden="true" className="h-4 w-4" />}
          onClick={addPerson}
        >
          Add person
        </WarmButton>
      }
    />
  );

  const intro = (
    <>
      <h1 className="wk-h1">People</h1>
      <p className="wk-sub">Everyone OpenSecond knows about, and what it remembers. Only you see this.</p>
    </>
  );

  if (demo) {
    return (
      <WarmPage testId="people-page" look="w3.2">
        {header}
        <div className="wk-pg flex min-h-0 flex-1 flex-col">
          {intro}
          <div className="wk-card w3-people">
            <div className="w3-people-list">
              <WarmSearchField
                value={search}
                onChange={setSearch}
                placeholder={`Search ${W3_DEMO_PEOPLE_COUNT} people`}
                label="Search people"
              />
              <div role="listbox" aria-label="People" className="grid gap-0.5">
                {W3_DEMO_PEOPLE.filter(
                  (p) => !search.trim() || `${p.name} ${p.line}`.toLowerCase().includes(search.trim().toLowerCase()),
                ).map((p, i) => (
                  <PersonRow key={p.id} name={p.name} line={p.line} selected={i === 0 && !search.trim()} onSelect={() => setSearch("")} />
                ))}
              </div>
            </div>
            <div className="w3-people-detail">
              <PersonHead name="Maya Patel" about={W3_DEMO_MAYA.about} onOpenChat={openChat} />
              <div className="w3-cols">
                <div>
                  <WarmLabel>What I remember</WarmLabel>
                  <p className="w3-remember">{W3_DEMO_MAYA.remember}</p>
                  <WarmLabel className="mt-6">Together</WarmLabel>
                  <div className="mt-1">
                    {W3_DEMO_MAYA.together.map(([k, v]) => (
                      <TogetherRow key={k} k={k} v={v} />
                    ))}
                  </div>
                </div>
                <div>
                  <WarmLabel>Your teammates and Maya</WarmLabel>
                  <div className="mt-1.5">
                    {W3_DEMO_MAYA.teammates.map((t) => (
                      <div key={t.name} className="flex items-start gap-3 py-[7px]">
                        <CastTile role={t.role} size={28} radius={9} />
                        <span className="wk-sm pt-[3px]">
                          <b>{t.name}</b> <span className="wk-mt">{t.did}</span>
                        </span>
                      </div>
                    ))}
                  </div>
                  <div className="wk-cw mt-[18px] px-4 py-3.5">
                    <div className="flex items-center gap-2.5">
                      <Icon name="calendar" aria-hidden="true" className="h-4 w-4" />
                      <b className="wk-sm">{W3_DEMO_MAYA.note.title}</b>
                    </div>
                    <p className="wk-sm wk-mt mt-1.5">{W3_DEMO_MAYA.note.text}</p>
                  </div>
                </div>
              </div>
              <div className="mt-[26px] flex items-center gap-2">
                <WarmButton>Edit what I remember</WarmButton>
                <WarmButton tone="quiet">Forget Maya</WarmButton>
              </div>
            </div>
          </div>
        </div>
      </WarmPage>
    );
  }

  return (
    <WarmPage testId="people-page" look="w3.2">
      {header}
      <div className="wk-pg flex min-h-0 flex-1 flex-col">
        {intro}
        <div className="wk-card w3-people">
          <div className="w3-people-list">
            <WarmSearchField
              value={search}
              onChange={setSearch}
              placeholder={facts.length > 0 ? `Search ${peopleCount} people` : "Search people"}
              label="Search people"
            />
            <div role="listbox" aria-label="People" className="grid gap-0.5">
              {loadingFacts && people.length === 0 ? (
                <div className="wk-meta wk-mt p-3">Loading people…</div>
              ) : people.length === 0 ? (
                <div className="wk-meta wk-mt p-3">No matching people found.</div>
              ) : (
                people.map((person) => (
                  <PersonRow
                    key={person.id}
                    name={person.title}
                    line={person.now ?? person.text}
                    selected={selected?.id === person.id}
                    important={Boolean(person.important)}
                    onSelect={() => setSelectedId(person.id)}
                  />
                ))
              )}
            </div>
          </div>

          <div className="w3-people-detail">
            {!selected ? (
              <EmptyState
                icon={<Icon name="users" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="Select a person"
                description="Choose someone to see what OpenSecond remembers, your chats together and the tasks that name them."
              />
            ) : (
              <>
                <PersonHead
                  name={selected.title}
                  about={[selected.source, `Updated ${formatDay(selected.updated)}`, selected.project].filter(Boolean).join(" · ")}
                  onOpenChat={openChat}
                />
                <div className="w3-cols">
                  <div>
                    <WarmLabel>What I remember</WarmLabel>
                    {editingNote ? (
                      <div className="mt-2.5 flex flex-col gap-2.5">
                        <Textarea rows={4} aria-label="What I remember" value={noteDraft} onChange={(e) => setNoteDraft(e.target.value)} />
                        <Input
                          aria-label="What's going on for them now"
                          value={nowDraft}
                          onChange={(e) => setNowDraft(e.target.value)}
                          placeholder="What's going on for them right now…"
                        />
                        <div className="flex gap-2">
                          <WarmButton
                            size="sm"
                            tone="ink"
                            disabled={saving || !noteDraft.trim()}
                            onClick={() => {
                              savePersonNotes(selected).catch(() => undefined);
                            }}
                          >
                            Save
                          </WarmButton>
                          <WarmButton size="sm" tone="quiet" onClick={() => setEditingNote(false)}>
                            Cancel
                          </WarmButton>
                        </div>
                      </div>
                    ) : (
                      <p className="w3-remember">{selected.text}</p>
                    )}
                    <WarmLabel className="mt-6">Together</WarmLabel>
                    <div className="mt-1">
                      <TogetherRow
                        k="Open tasks"
                        v={
                          loadingTasks ? (
                            "Looking…"
                          ) : relatedTasks.length === 0 ? (
                            "No task names them"
                          ) : (
                            <span className="flex flex-col items-end gap-0.5">
                              {relatedTasks.slice(0, 3).map((task) => (
                                <button
                                  key={task.key}
                                  type="button"
                                  className="wk-lnk ink"
                                  onClick={() => {
                                    if (task.taskId != null) {
                                      openThreadInPane(store, {
                                        kind: "task",
                                        taskId: task.taskId,
                                        ...(task.channelId != null ? { roomId: task.channelId } : {}),
                                      });
                                    } else if (task.threadRoomId != null) {
                                      openThreadInPane(store, {
                                        kind: "threadRoom",
                                        threadRoomId: task.threadRoomId,
                                        ...(task.channelId != null ? { hostRoomId: task.channelId } : {}),
                                      });
                                    }
                                  }}
                                >
                                  {task.title}
                                </button>
                              ))}
                            </span>
                          )
                        }
                      />
                      {selected.chats && selected.chats.length > 0 && (
                        <TogetherRow
                          k="Chats"
                          v={
                            <span className="flex flex-wrap justify-end gap-x-2">
                              {selected.chats.map((chatName) => (
                                <button key={chatName} type="button" className="wk-lnk ink" onClick={() => jumpToChat(chatName)}>
                                  {chatName}
                                </button>
                              ))}
                            </span>
                          }
                        />
                      )}
                      {selected.project && <TogetherRow k="Shared space" v={selected.project} />}
                      <TogetherRow
                        k="Their messages wake OpenSecond"
                        v={
                          <WarmSwitch
                            checked={Boolean(selected.important)}
                            label="Their messages wake OpenSecond at once"
                            onChange={(checked) => {
                              toggleImportant(selected, checked).catch(() => undefined);
                            }}
                          />
                        }
                      />
                    </div>
                  </div>
                  <div>
                    {selected.now && (
                      <div data-testid="person-now" className="wk-cw px-4 py-3.5">
                        <div className="flex items-center gap-2.5">
                          <Icon name="sparkles" aria-hidden="true" className="h-4 w-4" />
                          <b className="wk-sm">Now{selected.nowAt ? ` · ${formatDay(selected.nowAt)}` : ""}</b>
                        </div>
                        <p className="wk-sm wk-mt mt-1.5">{selected.now}</p>
                      </div>
                    )}
                  </div>
                </div>
                <div className="mt-[26px] flex items-center gap-2">
                  <WarmButton onClick={() => setEditingNote((v) => !v)}>{editingNote ? "Stop editing" : "Edit what I remember"}</WarmButton>
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </WarmPage>
  );
}

function PersonRow({
  name,
  line,
  selected,
  important,
  onSelect,
}: {
  name: string;
  line: string;
  selected: boolean;
  important?: boolean;
  onSelect: () => void;
}) {
  return (
    <button type="button" role="option" aria-selected={selected} className="wk-li h-[62px]" onClick={onSelect}>
      <span aria-hidden="true" className="w3-av wk-sm h-[38px] w-[38px]">
        {initials(name)}
      </span>
      <span className="wk-li-t">
        <b>{name}</b>
        <p>{line}</p>
      </span>
      {important && <Icon name="bell" aria-label="Wakes OpenSecond" className="h-3.5 w-3.5 text-[var(--eh-sun-text)]" />}
    </button>
  );
}

function PersonHead({ name, about, onOpenChat }: { name: string; about: string; onOpenChat: () => void }) {
  return (
    <div className="flex items-center gap-4">
      <span aria-hidden="true" className="w3-av text-card-title h-16 w-16">
        {initials(name)}
      </span>
      <div className="min-w-0">
        <h2 className="w3-person-h">{name}</h2>
        <div className="wk-sm wk-mt">{about}</div>
      </div>
      <span className="wk-fl" />
      <WarmButton size="sm" icon={<Icon name="message" aria-hidden="true" className="h-4 w-4" />} onClick={onOpenChat}>
        Open chat
      </WarmButton>
    </div>
  );
}

function TogetherRow({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex min-h-11 items-center justify-between gap-4 border-b border-[var(--eh-border-subtle)] py-2">
      <span className="wk-sm wk-mt">{k}</span>
      <span className="wk-sm text-right font-medium">{v}</span>
    </div>
  );
}
