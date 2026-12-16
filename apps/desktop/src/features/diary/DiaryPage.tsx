import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Note } from "@/api/types.ts";
import { ApiError } from "@/api/client.ts";
import { Badge, Button, Card, CardBody, Dialog, EmptyState, Input, Textarea, useToast, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import {
  MAX_NOTE_LEN,
  generateNoteUid,
  loadDiaryBook,
  localIsoDayNow,
  mergeBookNotes,
  saveDiaryBook,
  type DiaryBook,
} from "./diaryStore.ts";

function formatDayHeading(dayIso: string): string {
  const today = localIsoDayNow();
  if (dayIso === today) return "Today";
  const [y, m, day] = dayIso.split("-").map((n) => Number.parseInt(n, 10));
  if (y === undefined || m === undefined || day === undefined || !Number.isFinite(y) || !Number.isFinite(m) || !Number.isFinite(day)) {
    return dayIso;
  }
  const d = new Date(y, m - 1, day);
  const now = new Date();
  const diffDays = Math.round((new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() - d.getTime()) / 86_400_000);
  if (diffDays === 1) return "Yesterday";
  if (diffDays > 1 && diffDays < 6) return d.toLocaleDateString(undefined, { weekday: "long" });
  if (d.getFullYear() === now.getFullYear()) return d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
  return d.toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });
}

/** Daily quick notes stream with search, Go-to-day navigation, offline-first outbox sync, and inline editor. */
export function DiaryPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";

  const [book, setBook] = useState<DiaryBook>(() => loadDiaryBook(isPreview));
  const [search, setSearch] = useState("");
  const [jumpDay, setJumpDay] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [editorTarget, setEditorTarget] = useState<{ mode: "new" } | { mode: "edit"; note: Note } | null>(null);
  const [editorText, setEditorText] = useState("");
  const [saving, setSaving] = useState(false);
  const dayRefs = useRef<Record<string, HTMLDivElement | null>>({});

  const persist = useCallback(
    (updater: (prev: DiaryBook) => DiaryBook) => {
      setBook((prev) => {
        const next = updater(prev);
        saveDiaryBook(next, isPreview);
        return next;
      });
    },
    [isPreview],
  );

  useEffect(() => {
    setBook(loadDiaryBook(isPreview));
  }, [isPreview]);

  const syncOutboxAndReload = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return;

    let current = loadDiaryBook(false);
    const pending = Object.values(current.outbox).sort((a, b) => a.at.localeCompare(b.at));
    for (const entry of pending) {
      try {
        await client.saveNote({ uid: entry.uid, text: entry.text, at: entry.at });
        current = loadDiaryBook(false);
        if (current.outbox[entry.uid]?.text === entry.text) {
          delete current.outbox[entry.uid];
          delete current.refused[entry.uid];
          saveDiaryBook(current, false);
        }
      } catch (err) {
        if (err instanceof ApiError && err.status >= 400 && err.status < 500 && err.status !== 408 && err.status !== 429) {
          current = loadDiaryBook(false);
          delete current.outbox[entry.uid];
          current.refused[entry.uid] = { note: entry, why: err.message };
          saveDiaryBook(current, false);
          setBook(current);
          setProblem(`A note wasn't saved: ${err.message}`);
        } else {
          return;
        }
      }
    }

    try {
      const remote = await client.listNotes();
      persist((prev) => ({ ...prev, notes: remote.notes }));
      setProblem(null);
    } catch {
      // Keep local snapshot
    }
  }, [connectionMode, persist, store]);

  useEffect(() => {
    syncOutboxAndReload().catch(() => undefined);
    if (isPreview) return undefined;
    const id = setInterval(() => {
      syncOutboxAndReload().catch(() => undefined);
    }, 30_000);
    return () => clearInterval(id);
  }, [syncOutboxAndReload, isPreview]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setEditorText(book.draft);
        setEditorTarget({ mode: "new" });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [book.draft]);

  const allNotes = useMemo(() => mergeBookNotes(book), [book]);

  const groupedDays = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = allNotes.filter((n) => !q || n.text.toLowerCase().includes(q) || n.day.includes(q));
    const byDay = new Map<string, Note[]>();
    for (const note of filtered) {
      const list = byDay.get(note.day) ?? [];
      list.push(note);
      byDay.set(note.day, list);
    }
    const sortedDays = [...byDay.keys()].sort((a, b) => b.localeCompare(a));
    return sortedDays.map((day) => {
      const list = byDay.get(day)!;
      const mine = list.filter((n) => n.who !== "assistant").sort((a, b) => a.at.localeCompare(b.at));
      const assistant = list.filter((n) => n.who === "assistant").sort((a, b) => a.at.localeCompare(b.at));
      return { day, notes: [...mine, ...assistant] };
    });
  }, [allNotes, search]);

  const scrollToDay = (targetDay: string) => {
    setJumpDay(targetDay);
    if (!targetDay) return;
    const match = groupedDays.find((g) => g.day <= targetDay)?.day ?? groupedDays[groupedDays.length - 1]?.day;
    if (match && dayRefs.current[match]) {
      dayRefs.current[match]?.scrollIntoView?.({ behavior: "smooth", block: "start" });
    }
  };

  const overCount = editorText.trim().length - MAX_NOTE_LEN;

  const commitEditor = async () => {
    if (!editorTarget || overCount > 0) return;
    const trimmed = editorText.trim();
    if (editorTarget.mode === "new" && !trimmed) return;

    setSaving(true);
    try {
      const nowIso = new Date().toISOString();
      const uid = editorTarget.mode === "edit" ? editorTarget.note.uid : generateNoteUid();
      const day = editorTarget.mode === "edit" ? editorTarget.note.day : localIsoDayNow();
      const at = editorTarget.mode === "edit" ? editorTarget.note.at : nowIso;

      const updatedNote: Note = {
        uid,
        who: "owner",
        day,
        at,
        text: trimmed,
        created: editorTarget.mode === "edit" ? editorTarget.note.created : nowIso,
        updated: nowIso,
      };

      const client = store.getState().getClient();
      if (!client || isPreview) {
        persist((prev) => ({
          ...prev,
          notes: trimmed === "" ? prev.notes.filter((n) => n.uid !== uid) : [...prev.notes.filter((n) => n.uid !== uid), updatedNote],
          draft: editorTarget.mode === "new" ? "" : prev.draft,
        }));
      } else {
        persist((prev) => ({
          ...prev,
          outbox: { ...prev.outbox, [uid]: updatedNote },
          draft: editorTarget.mode === "new" ? "" : prev.draft,
        }));
        await syncOutboxAndReload();
      }
      setEditorTarget(null);
      pushToast({ title: trimmed ? "Note saved" : "Note deleted", tone: "success" });
    } finally {
      setSaving(false);
    }
  };

  const deleteNote = async (note: Note) => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      persist((prev) => ({ ...prev, notes: prev.notes.filter((n) => n.uid !== note.uid) }));
      pushToast({ title: "Note deleted", tone: "info" });
      return;
    }
    persist((prev) => ({ ...prev, outbox: { ...prev.outbox, [note.uid]: { ...note, text: "" } } }));
    await syncOutboxAndReload();
  };

  return (
    <div data-testid="diary-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-column flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Diary</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">Daily quick notes stream with offline-first outbox sync.</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="w-[180px]">
              <Input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                onClear={() => setSearch("")}
                placeholder="Search notes…"
                inputSize="sm"
                leading={<Icon name="search" className="h-3.5 w-3.5" />}
              />
            </div>
            <div className="w-[148px]">
              <Input
                type="date"
                aria-label="Go to day"
                max={localIsoDayNow()}
                value={jumpDay}
                onChange={(e) => scrollToDay(e.target.value)}
                inputSize="sm"
              />
            </div>
            <Button
              size="sm"
              variant="primary"
              iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
              onClick={() => {
                setEditorText(book.draft);
                setEditorTarget({ mode: "new" });
              }}
            >
              New note
            </Button>
          </div>
        </div>

        {problem && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]">
            <Icon name="triangle-alert" className="h-4 w-4 shrink-0" />
            <span>{problem}</span>
          </div>
        )}

        {groupedDays.length === 0 ? (
          <EmptyState
            icon={<Icon name="square-pen" className="h-5 w-5 text-[var(--eh-text)]" />}
            title="No notes yet"
            description="Jot down quick thoughts anytime; they sync automatically with your diary."
            action={
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  setEditorText("");
                  setEditorTarget({ mode: "new" });
                }}
              >
                New note
              </Button>
            }
          />
        ) : (
          <div className="flex flex-col gap-6">
            {groupedDays.map((group) => (
              <div
                key={group.day}
                ref={(el) => {
                  dayRefs.current[group.day] = el;
                }}
                className="flex flex-col gap-2"
              >
                <h2 className="border-b border-[var(--eh-border-subtle)] pb-1 text-list font-semibold text-[var(--eh-text)]">
                  {formatDayHeading(group.day)}
                </h2>
                {group.notes.map((note) => {
                  const isAssistant = note.who === "assistant";
                  const unsent = Boolean(book.outbox[note.uid]);
                  const refused = book.refused[note.uid];

                  if (isAssistant) {
                    return (
                      <Card key={note.uid} className="border-[var(--eh-text)]/25 bg-[var(--eh-selected-bg)]">
                        <CardBody className="flex items-start gap-2.5 py-3">
                          <Icon name="sparkles" className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-text)]" />
                          <div className="min-w-0 flex-1">
                            <div className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text)]">
                              Ember on the day
                            </div>
                            <p className="mt-0.5 whitespace-pre-wrap text-list text-[var(--eh-text)]">{note.text}</p>
                          </div>
                        </CardBody>
                      </Card>
                    );
                  }

                  return (
                    <div
                      key={note.uid}
                      className="group flex items-start gap-3 rounded-[var(--eh-radius-md)] px-2.5 py-2 transition-colors hover:bg-[var(--eh-hover)]"
                    >
                      <span className="w-[68px] shrink-0 pt-0.5 text-caption tabular-nums text-[var(--eh-text-faint)]">
                        {new Date(note.at).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
                      </span>
                      <div className="min-w-0 flex-1">
                        <p className="whitespace-pre-wrap text-list text-[var(--eh-text)]">{note.text}</p>
                        {(unsent || refused) && (
                          <div className="mt-1 flex items-center gap-2 text-micro">
                            {unsent && (
                              <Badge tone="warn">
                                <Icon name="cloud-off" className="mr-1 h-3 w-3" />
                                Not sent yet
                              </Badge>
                            )}
                            {refused && (
                              <Badge tone="danger">
                                <Icon name="triangle-alert" className="mr-1 h-3 w-3" />
                                {refused.why}
                              </Badge>
                            )}
                          </div>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label="Edit note"
                          iconLeft={<Icon name="edit" className="h-3.5 w-3.5" />}
                          onClick={() => {
                            setEditorText(note.text);
                            setEditorTarget({ mode: "edit", note });
                          }}
                        />
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label="Delete note"
                          iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                          onClick={() => {
                            deleteNote(note).catch(() => undefined);
                          }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        )}
      </div>

      <Dialog
        open={Boolean(editorTarget)}
        onOpenChange={(open) => {
          if (!open) {
            if (editorTarget?.mode === "new") {
              persist((prev) => ({ ...prev, draft: editorText }));
            }
            setEditorTarget(null);
          }
        }}
        title={editorTarget?.mode === "edit" ? formatDayHeading(editorTarget.note.day) : "Quick note"}
        footer={
          <>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                if (editorTarget?.mode === "new") {
                  persist((prev) => ({ ...prev, draft: editorText }));
                }
                setEditorTarget(null);
              }}
            >
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={saving}
              disabled={overCount > 0 || (editorTarget?.mode === "new" && !editorText.trim())}
              onClick={() => {
                commitEditor().catch(() => undefined);
              }}
            >
              Save (⌘↵)
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-2">
          <Textarea
            rows={5}
            maxRows={14}
            autoFocus
            value={editorText}
            onChange={(e) => setEditorText(e.target.value)}
            placeholder={editorTarget?.mode === "edit" ? "Note (clear text to delete)" : "What's on your mind?"}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                e.preventDefault();
                commitEditor().catch(() => undefined);
              }
            }}
          />
          {overCount > 0 && (
            <p className="text-caption text-[var(--eh-danger)]">
              Too long to save: remove {overCount} character(s) ({MAX_NOTE_LEN} max).
            </p>
          )}
        </div>
      </Dialog>
    </div>
  );
}
