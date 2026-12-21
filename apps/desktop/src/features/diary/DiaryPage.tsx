import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Note } from "@/api/types.ts";
import { ApiError } from "@/api/client.ts";
import { Badge, Button, CastTile, Dialog, DropdownMenu, EmptyState, Textarea, useToast, Icon } from "@/design-system/index.ts";
import { WarmButton, WarmCheck, WarmPage } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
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
import {
  DEMO_NOTES,
  DEMO_NOTE_FOLDERS,
  DEMO_NOTE_META,
  DEMO_NOTE_READ_BY,
  DEMO_NOTE_SUGGESTION,
  DEMO_NOTE_VIEWS,
  type DemoFolder,
} from "./notesDemo.ts";
import { boldRuns, noteDateLine, noteListWhen, readNote, setTodo } from "./notesModel.ts";
import "./notes.css";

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

type NotesView = "all" | "assistant" | (string & {});

interface ListGroup {
  label: string;
  notes: Note[];
}

function Bolded({ line }: { line: string }) {
  return <>{boldRuns(line).map((part, i) => (i % 2 === 1 ? <b key={i}>{part}</b> : <span key={i}>{part}</span>))}</>;
}

function FolderRow({ folder, on, onSelect }: { folder: DemoFolder; on: boolean; onSelect: () => void }) {
  return (
    <button
      type="button"
      className={`nt-f${on ? " on" : ""}${folder.detail ? " tall" : ""}`}
      aria-current={on ? "true" : undefined}
      data-testid={`notes-folder-${folder.id}`}
      onClick={onSelect}
    >
      <Icon name={folder.icon} aria-hidden="true" className="h-4 w-4" />
      <span className="nt-f-l">
        {folder.label}
        {folder.detail && <span className="wk-xs wk-ft block font-normal">{folder.detail}</span>}
      </span>
      <span className="wk-xs wk-ft font-normal">{folder.count}</span>
    </button>
  );
}

/**
 * Notes (W5.2): views and folders, the list grouped Pinned / Today / Earlier, and the open note with its to-dos. Keeps
 * the diary's offline-first outbox sync, search, Go to day, ⌘N and the editor. Folders, pins, privacy and teammates'
 * reads are not served yet, so live shows All notes and OpenSecond's notes only.
 */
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
  const itemRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const demo = useWarmDemo();
  const [view, setView] = useState<NotesView>("all");
  const [selectedUid, setSelectedUid] = useState<string | null>(null);
  const [demoNotes, setDemoNotes] = useState<Note[]>(() => [...DEMO_NOTES]);
  const [suggestionOpen, setSuggestionOpen] = useState(true);

  // The frame shows the sidebar folded to its rail; give it back when you leave.
  useEffect(() => {
    if (!demo) return undefined;
    const wasOpen = store.getState().sidebarOpen;
    store.getState().setSidebarOpen(false);
    return () => {
      if (wasOpen) store.getState().setSidebarOpen(true);
    };
  }, [demo, store]);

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

  const today = localIsoDayNow();
  const groups = useMemo<ListGroup[]>(() => {
    const q = search.trim().toLowerCase();
    const matches = (n: Note) => !q || n.text.toLowerCase().includes(q) || n.day.includes(q);
    if (demo) {
      const shown = demoNotes.filter((n) => {
        const meta = DEMO_NOTE_META[n.uid];
        if (!meta || !matches(n)) return false;
        if (view === "all") return true;
        if (view === "pinned") return meta.group === "Pinned";
        const folder = DEMO_NOTE_FOLDERS.find((f) => f.id === view);
        return Boolean(folder && folder.label === meta.folder);
      });
      return (["Pinned", "Today", "Earlier"] as const)
        .map((label) => ({ label, notes: shown.filter((n) => DEMO_NOTE_META[n.uid]?.group === label) }))
        .filter((g) => g.notes.length > 0);
    }
    const shown = allNotes
      .filter((n) => matches(n) && (view !== "assistant" || n.who === "assistant"))
      .sort((a, b) => b.at.localeCompare(a.at));
    return [
      { label: "Today", notes: shown.filter((n) => n.day === today) },
      { label: "Earlier", notes: shown.filter((n) => n.day !== today) },
    ].filter((g) => g.notes.length > 0);
  }, [allNotes, demo, demoNotes, search, today, view]);

  const listed = useMemo(() => groups.flatMap((g) => g.notes), [groups]);
  const selected = listed.find((n) => n.uid === selectedUid) ?? listed[0] ?? null;
  const doc = useMemo(() => (selected ? readNote(selected.text) : null), [selected]);
  const assistantCount = useMemo(() => allNotes.filter((n) => n.who === "assistant").length, [allNotes]);

  const scrollToDay = (targetDay: string) => {
    setJumpDay(targetDay);
    if (!targetDay) return;
    const match = listed.find((n) => n.day <= targetDay) ?? listed[listed.length - 1];
    if (match) {
      setSelectedUid(match.uid);
      itemRefs.current[match.uid]?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
    }
  };

  const overCount = editorText.trim().length - MAX_NOTE_LEN;

  /** Saves a note's text (new when `base` is null): locally in preview, through the outbox when connected. */
  const saveText = async (base: Note | null, trimmed: string, fromDraft: boolean) => {
    const nowIso = new Date().toISOString();
    const uid = base ? base.uid : generateNoteUid();
    const updatedNote: Note = {
      uid,
      who: "owner",
      day: base ? base.day : localIsoDayNow(),
      at: base ? base.at : nowIso,
      text: trimmed,
      created: base ? base.created : nowIso,
      updated: nowIso,
    };

    const client = store.getState().getClient();
    if (!client || isPreview) {
      persist((prev) => ({
        ...prev,
        notes: trimmed === "" ? prev.notes.filter((n) => n.uid !== uid) : [...prev.notes.filter((n) => n.uid !== uid), updatedNote],
        draft: fromDraft ? "" : prev.draft,
      }));
    } else {
      persist((prev) => ({
        ...prev,
        outbox: { ...prev.outbox, [uid]: updatedNote },
        draft: fromDraft ? "" : prev.draft,
      }));
      await syncOutboxAndReload();
    }
    return uid;
  };

  const commitEditor = async () => {
    if (!editorTarget || overCount > 0) return;
    const trimmed = editorText.trim();
    if (editorTarget.mode === "new" && !trimmed) return;

    setSaving(true);
    try {
      const uid = await saveText(editorTarget.mode === "edit" ? editorTarget.note : null, trimmed, editorTarget.mode === "new");
      if (trimmed) setSelectedUid(uid);
      setEditorTarget(null);
      pushToast({ title: trimmed ? "Note saved" : "Note deleted", tone: "success" });
    } finally {
      setSaving(false);
    }
  };

  const tickTodo = (note: Note, line: number, done: boolean) => {
    const text = setTodo(note.text, line, done);
    if (demo && DEMO_NOTE_META[note.uid]) {
      setDemoNotes((prev) => prev.map((n) => (n.uid === note.uid ? { ...n, text } : n)));
      return;
    }
    saveText(note, text, false).catch(() => undefined);
  };

  const openNew = () => {
    setEditorText(book.draft);
    setEditorTarget({ mode: "new" });
  };

  const askAbout = (title: string) => {
    const room = store.getState().activeRoom;
    store.getState().setDraft(room, `About my note “${title}”: `);
    store.getState().selectRoom(room);
  };

  const share = (note: Note) => {
    if (typeof navigator.clipboard?.writeText !== "function") return;
    navigator.clipboard.writeText(note.text).then(
      () => pushToast({ title: "Copied the note", tone: "success" }),
      () => pushToast({ title: "Couldn't copy the note", tone: "danger" }),
    );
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

  const demoMeta = selected && demo ? DEMO_NOTE_META[selected.uid] : undefined;
  const suggestion =
    demo && suggestionOpen && selected?.uid === DEMO_NOTE_SUGGESTION.uid
      ? doc?.todos.find((t) => t.text === DEMO_NOTE_SUGGESTION.todo && !t.done)
      : undefined;
  const unsent = selected ? Boolean(book.outbox[selected.uid]) : false;
  const refused = selected ? book.refused[selected.uid] : undefined;

  return (
    <WarmPage testId="diary-page" look="w5.2" className="nt-body">
      <nav aria-label="Notes folders" className="nt-folders" data-testid="notes-folders">
        {demo ? (
          <>
            {DEMO_NOTE_VIEWS.map((f) => (
              <FolderRow key={f.id} folder={f} on={view === f.id} onSelect={() => setView(f.id)} />
            ))}
            <div className="wk-lbl nt-folders-lbl">Folders</div>
            {DEMO_NOTE_FOLDERS.map((f) => (
              <FolderRow key={f.id} folder={f} on={view === f.id} onSelect={() => setView(f.id)} />
            ))}
            <button type="button" className="nt-newf" onClick={() => pushToast({ title: "Folders are coming soon", tone: "info" })}>
              <Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" /> New folder
            </button>
          </>
        ) : (
          <>
            <FolderRow
              folder={{ id: "all", label: "All notes", count: allNotes.length, icon: "file-text" }}
              on={view === "all"}
              onSelect={() => setView("all")}
            />
            {assistantCount > 0 && (
              <FolderRow
                folder={{ id: "assistant", label: "From OpenSecond", count: assistantCount, icon: "sparkles" }}
                on={view === "assistant"}
                onSelect={() => setView("assistant")}
              />
            )}
            <label className="nt-jump">
              <span className="wk-lbl">Go to day</span>
              <span className="wk-inp">
                <input
                  type="date"
                  aria-label="Go to day"
                  max={localIsoDayNow()}
                  value={jumpDay}
                  onChange={(e) => scrollToDay(e.target.value)}
                />
              </span>
            </label>
          </>
        )}
      </nav>

      <section aria-label="Notes" className="nt-list">
        <div className="nt-list-top">
          <label className="wk-inp">
            <Icon name="search" aria-hidden="true" className="h-4 w-4" />
            <input
              type="search"
              aria-label="Search notes"
              placeholder="Search notes"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && search) {
                  e.stopPropagation();
                  setSearch("");
                }
              }}
            />
          </label>
          <button type="button" className="nt-new" aria-label="New note" title="New note (⌘N)" data-testid="notes-new" onClick={openNew}>
            <Icon name="plus" aria-hidden="true" className="h-4 w-4" />
          </button>
        </div>
        <div className="nt-items" data-testid="notes-list">
          {groups.map((group) => (
            <div key={group.label} role="group" aria-label={group.label}>
              <div className="wk-lbl nt-group">{group.label}</div>
              {group.notes.map((note) => {
                const read = readNote(note.text);
                const meta = demo ? DEMO_NOTE_META[note.uid] : undefined;
                const on = note.uid === selected?.uid;
                return (
                  <button
                    key={note.uid}
                    type="button"
                    ref={(el) => {
                      itemRefs.current[note.uid] = el;
                    }}
                    className={on ? "nt-item on" : "nt-item"}
                    aria-current={on ? "true" : undefined}
                    data-testid={`note-item-${note.uid}`}
                    onClick={() => setSelectedUid(note.uid)}
                    onDoubleClick={() => {
                      setEditorText(note.text);
                      setEditorTarget({ mode: "edit", note });
                    }}
                  >
                    <div className="nt-item-t">
                      {note.who === "assistant" && <Icon name="sparkles" aria-label="From OpenSecond" className="h-3.5 w-3.5 shrink-0" />}
                      <span>{read.title}</span>
                      {book.outbox[note.uid] && <Icon name="cloud-off" aria-label="Not sent yet" className="h-3.5 w-3.5 shrink-0" />}
                    </div>
                    <div className="nt-item-p">
                      <b>{meta?.when ?? noteListWhen(note.at)}</b> <span className="wk-ft">{meta?.preview ?? read.preview}</span>
                    </div>
                  </button>
                );
              })}
            </div>
          ))}
          {groups.length === 0 && allNotes.length > 0 && <p className="wk-xs wk-ft px-2.5 py-4">No notes match.</p>}
        </div>
      </section>

      <div className="nt-pane">
        <WarmPageHeader
          testId="notes-header"
          subtitle={
            <span className="nt-crumb">
              <span>{demoMeta?.folder ?? (selected?.who === "assistant" ? "From OpenSecond" : "All notes")}</span>
              {demoMeta && (
                <>
                  <span className="wk-ft">·</span>
                  <button type="button" className="wk-chip" aria-label="Who can read this note">
                    <i className="wk-dot ok" aria-hidden="true" />
                    Your teammates can read this
                    <Icon name="chevron-down" aria-hidden="true" className="h-3 w-3" />
                  </button>
                </>
              )}
            </span>
          }
          actions={
            selected && doc ? (
              <>
                <WarmButton
                  size="sm"
                  icon={<Icon name="sparkles" aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={() => askAbout(doc.title)}
                >
                  Ask about this note
                </WarmButton>
                <WarmButton size="sm" onClick={() => share(selected)}>
                  Share
                </WarmButton>
                {selected.who !== "assistant" && (
                  <DropdownMenu
                    align="end"
                    aria-label="Note actions"
                    items={[
                      {
                        id: "edit",
                        label: "Edit note",
                        icon: <Icon name="edit" aria-hidden="true" className="h-3.5 w-3.5" />,
                        onSelect: () => {
                          setEditorText(selected.text);
                          setEditorTarget({ mode: "edit", note: selected });
                        },
                      },
                      {
                        id: "delete",
                        label: "Delete note",
                        danger: true,
                        icon: <Icon name="trash" aria-hidden="true" className="h-3.5 w-3.5" />,
                        onSelect: () => {
                          deleteNote(selected).catch(() => undefined);
                        },
                      },
                    ]}
                    trigger={({ toggle, ...aria }) => (
                      <WarmButton
                        size="sm"
                        tone="quiet"
                        aria-label="More for this note"
                        data-testid="note-more"
                        onClick={toggle}
                        icon={<Icon name="more-horizontal" aria-hidden="true" className="h-4 w-4" />}
                        {...aria}
                      />
                    )}
                  />
                )}
              </>
            ) : null
          }
        />
        {problem && (
          <div className="nt-problem" role="alert">
            <Icon name="triangle-alert" aria-hidden="true" className="h-4 w-4 shrink-0" />
            <span>{problem}</span>
          </div>
        )}
        {selected && doc ? (
          <article className="wk-scroll" data-testid="note-reader">
            <div className="nt-read">
              <div className="wk-xs wk-ft nt-date">
                {noteDateLine(selected.at)}
                {selected.who === "assistant" ? " · from OpenSecond" : ""}
              </div>
              {(unsent || refused) && (
                <div className="nt-flags">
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
              <h1 className="nt-title">{doc.title}</h1>
              {doc.body.map((line, i) => (
                <p key={i} className="nt-p">
                  <Bolded line={line} />
                </p>
              ))}
              {doc.todos.length > 0 && (
                <>
                  <h2 className="nt-todo-h">To do</h2>
                  <div className="nt-todos" data-testid="note-todos">
                    {doc.todos.map((todo) => (
                      <div key={todo.line} className={todo.done ? "nt-todo done" : "nt-todo"}>
                        <WarmCheck
                          checked={todo.done}
                          label={todo.text}
                          onChange={selected.who === "assistant" ? undefined : (next) => tickTodo(selected, todo.line, next)}
                        />
                        <span>{todo.text}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}
              {suggestion && (
                <div className="nt-sugg" data-testid="note-suggestion">
                  <CastTile role="scout" size={34} radius={10} />
                  <div className="nt-sugg-t">
                    <p>
                      <b>{DEMO_NOTE_SUGGESTION.lead}</b> {DEMO_NOTE_SUGGESTION.text}
                    </p>
                    <div className="wk-xs wk-ft mt-[3px]">{DEMO_NOTE_SUGGESTION.source}</div>
                  </div>
                  <WarmButton size="sm" onClick={() => setSuggestionOpen(false)}>
                    Dismiss
                  </WarmButton>
                  <WarmButton
                    size="sm"
                    tone="sun"
                    onClick={() => {
                      tickTodo(selected, suggestion.line, true);
                      setSuggestionOpen(false);
                    }}
                  >
                    Yes, tick it off
                  </WarmButton>
                </div>
              )}
              {demoMeta && (
                <div className="wk-xs wk-ft nt-readby">
                  <Icon name="eye" aria-hidden="true" className="h-3.5 w-3.5" /> {DEMO_NOTE_READ_BY}
                </div>
              )}
            </div>
          </article>
        ) : (
          <div className="nt-empty">
            <EmptyState
              icon={<Icon name="square-pen" className="h-5 w-5 text-[var(--eh-text)]" />}
              title="No notes yet"
              description="Jot down quick thoughts anytime; they sync with your notes on every device."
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
    </WarmPage>
  );
}
