import { useEffect, useState } from "react";
import type { Note } from "@/api/types.ts";
import { Button, Card, CardBody, Dialog, Textarea, useToast, Icon } from "@/design-system/index.ts";
import {
  MAX_NOTE_LEN,
  generateNoteUid,
  loadDiaryBook,
  localIsoDayNow,
  mergeBookNotes,
  saveDiaryBook,
} from "@/features/diary/diaryStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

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
      pushToast({ title: "Saved quick note to Diary", tone: "success" });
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
      description="Capture a thought directly into today’s Diary."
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
            Open Diary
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
    <div data-testid="quick-note-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-6">
      <div className="mx-auto flex w-full max-w-[620px] flex-col gap-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Icon name="sticky-note" className="h-5 w-5 text-[var(--eh-text)]" />
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Quick Note</h1>
          </div>
          <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "diary" })}>
            Open full Diary
          </Button>
        </div>

        <Card>
          <CardBody className="flex flex-col gap-3">
            <Textarea
              rows={6}
              maxRows={14}
              autoFocus
              value={ctrl.text}
              onChange={(e) => {
                ctrl.setText(e.target.value);
                ctrl.persistDraft(e.target.value);
              }}
              placeholder="Capture a quick note (⌘/Ctrl+Enter to append to today’s diary)…"
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                  e.preventDefault();
                  ctrl.save().catch(() => undefined);
                }
              }}
            />
            {overCount > 0 && <p className="text-caption text-[var(--eh-danger)]">Remove {overCount} character(s) to save.</p>}
            <div className="flex justify-end">
              <Button
                size="sm"
                variant="primary"
                loading={ctrl.saving}
                disabled={!ctrl.text.trim() || overCount > 0}
                onClick={() => {
                  ctrl.save().catch(() => undefined);
                }}
              >
                Save to Diary (⌘↵)
              </Button>
            </div>
          </CardBody>
        </Card>

        {ctrl.todayNotes.length > 0 && (
          <Card>
            <CardBody className="flex flex-col gap-2">
              <div className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
                Today’s notes ({ctrl.todayNotes.length})
              </div>
              {ctrl.todayNotes
                .slice()
                .reverse()
                .map((n) => (
                  <div key={n.uid} className="border-b border-[var(--eh-border-subtle)] pb-2 last:border-b-0 last:pb-0">
                    <div className="text-micro tabular-nums text-[var(--eh-text-faint)]">
                      {new Date(n.at).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
                    </div>
                    <div className="text-list text-[var(--eh-text)]">{n.text}</div>
                  </div>
                ))}
            </CardBody>
          </Card>
        )}
      </div>
    </div>
  );
}
