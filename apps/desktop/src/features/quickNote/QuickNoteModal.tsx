import { useEffect, useState } from "react";
import type { Note } from "@/api/types.ts";
import { Button, Dialog, Textarea, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmLabel, WarmPage } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { MAX_NOTE_LEN, generateNoteUid, localIsoDayNow, mergeBookNotes } from "@opensecond/ext-diary/model";
import { createDiaryBookStorage } from "@opensecond/ext-diary/store";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const diaryBookStorage = createDiaryBookStorage(desktopRawHostStorage);
const loadDiaryBook = (isPreview: boolean) => diaryBookStorage.load(isPreview);
const saveDiaryBook = (book: Parameters<typeof diaryBookStorage.save>[0], isPreview = false) => diaryBookStorage.save(book, isPreview);

function useQuickNoteController() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";

  const [text, setText] = useState(() => loadDiaryBook(isPreview).draft);
  const [todayNotes, setTodayNotes] = useState<Note[]>(() =>
    mergeBookNotes(loadDiaryBook(isPreview)).filter((n) => n.who !== "assistant" && n.day === localIsoDayNow()),
  );
  const [saving, setSaving] = useState(false);

  const reload = () => {
    const b = loadDiaryBook(isPreview);
    setText(b.draft);
    setTodayNotes(mergeBookNotes(b).filter((n) => n.who !== "assistant" && n.day === localIsoDayNow()));
  };

  const persistDraft = (val: string) => {
    const b = loadDiaryBook(isPreview);
    saveDiaryBook({ ...b, draft: val }, isPreview);
  };

  const save = async (): Promise<boolean> => {
    const trimmed = text.trim();
    if (!trimmed || trimmed.length > MAX_NOTE_LEN) return false;
    setSaving(true);
    try {
      const nowIso = new Date().toISOString();
      const note: Note = {
        uid: generateNoteUid(),
        who: "owner",
        day: localIsoDayNow(),
        at: nowIso,
        text: trimmed,
        created: nowIso,
        updated: nowIso,
      };
      const book = loadDiaryBook(isPreview);
      const client = store.getState().getClient();
      if (!client || isPreview) {
        const nextBook = { ...book, notes: [...book.notes, note], draft: "" };
        saveDiaryBook(nextBook, isPreview);
      } else {
        const nextOutbox = { ...book.outbox, [note.uid]: note };
        saveDiaryBook({ ...book, outbox: nextOutbox, draft: "" }, false);
        try {
          await client.saveNote({ uid: note.uid, text: note.text, at: note.at });
          const after = loadDiaryBook(false);
          delete after.outbox[note.uid];
          delete after.refused[note.uid];
          const deduped = [...after.notes.filter((n) => n.uid !== note.uid), note];
          saveDiaryBook({ ...after, notes: deduped }, false);
        } catch {
          // Leave queued in outbox so DiaryPage syncs when reachable
        }
      }
      setText("");
      reload();
      pushToast({ title: "Saved to today’s notes", tone: "success" });
      return true;
    } finally {
      setSaving(false);
    }
  };

  return { text, setText, todayNotes, saving, reload, persistDraft, save };
}

/** Global Quick Note capture modal (`Cmd/Ctrl+Shift+N`). */
export function QuickNoteModal() {
  const store = useWorkspaceStoreApi();
  const open = useWorkspace((s) => s.quickNoteOpen);
  const ctrl = useQuickNoteController();

  useEffect(() => {
    if (open) ctrl.reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reload snapshot whenever modal opens
  }, [open]);

  const overCount = ctrl.text.trim().length - MAX_NOTE_LEN;

  const close = () => {
    ctrl.persistDraft(ctrl.text);
    store.getState().setQuickNoteOpen(false);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      title="Quick note"
      description="Capture a thought straight into today’s notes."
      footer={
        <>
          <Button size="sm" variant="ghost" onClick={close}>
            Close
          </Button>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => {
              close();
              store.getState().navigate({ kind: "diary" });
            }}
          >
            Open notes
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={ctrl.saving}
            disabled={!ctrl.text.trim() || overCount > 0}
            onClick={() => {
              ctrl
                .save()
                .then((ok) => {
                  if (ok) store.getState().setQuickNoteOpen(false);
                })
                .catch(() => undefined);
            }}
          >
            Save (⌘↵)
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <Textarea
          rows={4}
          maxRows={10}
          autoFocus
          value={ctrl.text}
          onChange={(e) => ctrl.setText(e.target.value)}
          placeholder="What's on your mind?"
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
              e.preventDefault();
              ctrl
                .save()
                .then((ok) => {
                  if (ok) store.getState().setQuickNoteOpen(false);
                })
                .catch(() => undefined);
            }
          }}
        />
        {overCount > 0 && <p className="text-caption text-[var(--eh-danger)]">Remove {overCount} character(s) to save.</p>}
        {ctrl.todayNotes.length > 0 && (
          <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-2">
            <div className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
              Today ({ctrl.todayNotes.length})
            </div>
            {ctrl.todayNotes
              .slice()
              .reverse()
              .slice(0, 4)
              .map((n) => (
                <div key={n.uid} className="line-clamp-2 text-caption text-[var(--eh-text-muted)]">
                  · {n.text}
                </div>
              ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}

/** Dedicated Quick Note route (`opensecond://note` / sidebar Quick Note). */
export function QuickNoteView() {
  const store = useWorkspaceStoreApi();
  const ctrl = useQuickNoteController();
  const overCount = ctrl.text.trim().length - MAX_NOTE_LEN;

  return (
    <WarmPage testId="quick-note-page" look="w5.2-quick">
      <WarmPageHeader
        icon="sticky-note"
        title="Quick note"
        subtitle="· saved to today’s notes"
        actions={
          <WarmButton size="sm" onClick={() => store.getState().navigate({ kind: "diary" })}>
            Open all notes
          </WarmButton>
        }
      />
      <div className="wk-scroll">
        <div className="wk-pg mx-auto flex w-full max-w-[680px] flex-col gap-4">
          <div className="wk-card flex flex-col gap-3 p-4">
            <Textarea
              rows={6}
              maxRows={14}
              autoFocus
              value={ctrl.text}
              onChange={(e) => {
                ctrl.setText(e.target.value);
                ctrl.persistDraft(e.target.value);
              }}
              placeholder="Capture a quick note (⌘/Ctrl+Enter to add it to today’s notes)…"
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                  e.preventDefault();
                  ctrl.save().catch(() => undefined);
                }
              }}
            />
            {overCount > 0 && <p className="text-caption text-[var(--eh-danger)]">Remove {overCount} character(s) to save.</p>}
            <div className="flex justify-end">
              <WarmButton
                size="sm"
                tone="ink"
                disabled={ctrl.saving || !ctrl.text.trim() || overCount > 0}
                onClick={() => {
                  ctrl.save().catch(() => undefined);
                }}
              >
                Save note (⌘↵)
              </WarmButton>
            </div>
          </div>

          {ctrl.todayNotes.length > 0 && (
            <section aria-label="Today’s notes" className="flex flex-col">
              <WarmLabel className="px-1 pb-1">Today · {ctrl.todayNotes.length}</WarmLabel>
              {ctrl.todayNotes
                .slice()
                .reverse()
                .map((n) => (
                  <div key={n.uid} className="border-b border-[var(--eh-border-subtle)] px-1 py-2.5 last:border-b-0">
                    <div className="wk-xs wk-ft tabular-nums">
                      {new Date(n.at).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}
                    </div>
                    <div className="whitespace-pre-wrap text-body text-[var(--eh-text)]">{n.text}</div>
                  </div>
                ))}
            </section>
          )}
        </div>
      </div>
    </WarmPage>
  );
}
