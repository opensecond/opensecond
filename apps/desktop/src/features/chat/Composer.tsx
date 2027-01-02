import {
  Suspense,
  lazy,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ClipboardEvent,
  type Ref,
} from "react";
import type { BusySendMode } from "@/api/types.ts";
import { Button, Chip, DropdownMenu, IconButton, Textarea, Tooltip, cn, useToast, Icon, type IconName } from "@/design-system/index.ts";
import { isHeicFile } from "@/features/fileViewer/heicClient.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import type { ComposerAttachment, ReplyTarget } from "@/state/workspaceStore.ts";
import type { ScheduledMessageItem } from "@opensecond/client-sync/scheduledAndGestures";
import { ContextIndicator } from "./ContextIndicator.tsx";
import type { PreviewableComposerImage } from "./ComposerImageLightbox.tsx";

const loadPhase5 = () => import("./SendOptionsPopover.tsx");
const LazyComposerImageLightbox = lazy(() => import("./ComposerImageLightbox.tsx").then((m) => ({ default: m.ComposerImageLightbox })));
const LazySendOptionsPopover = lazy(() => loadPhase5().then((m) => ({ default: m.SendOptionsPopover })));
const LazyScheduledMessagesTray = lazy(() => loadPhase5().then((m) => ({ default: m.ScheduledMessagesTray })));
import { QuoteCard } from "./QuoteCard.tsx";
import { hasQuoteComment } from "./quoteTargets.ts";
import { RuntimeCapsule } from "./RuntimeCapsule.tsx";
import type { ComposerTarget } from "./composerTarget.ts";
import { useComposerMentions } from "./useComposerMentions.tsx";

const EMPTY_ATTACHMENTS: readonly ComposerAttachment[] = [];
const EMPTY_REPLIES: readonly ReplyTarget[] = [];

export interface ComposerProps {
  /**
   * The room this composer speaks in: its model and machine, context and queue mode show in the toolbar. With a
   * `target`, the room whose runtime the target runs on (null when it has none).
   */
  roomId: number | null;
  roomName: string;
  isMac?: boolean;
  isWorking: boolean;
  voiceSupported: boolean;
  onPickFilesRequest?: () => Promise<void>;
  /** Both are the 2-zone card: `stacked` gives Ask Home a taller text zone; `compact` (default) is the thread composer. */
  variant?: "stacked" | "compact";
  placeholder?: string;
  inputRef?: Ref<HTMLTextAreaElement>;
  /** Send somewhere other than the room's own chat (a task thread, a run): the page owns the draft, files and send. */
  target?: ComposerTarget;
}

export interface ComposerTemplate {
  id: string;
  icon: IconName;
  label: string;
  prompt: string;
}

/** Templates prefill the composer; they never send on their own. */
export const COMPOSER_TEMPLATES: readonly ComposerTemplate[] = [
  {
    id: "plan-day",
    icon: "calendar",
    label: "Plan my day",
    prompt: "Help me prioritize my top 3 tasks for today and draft a calm focus schedule.",
  },
  {
    id: "summarize",
    icon: "file-text",
    label: "Summarize a file or note",
    prompt: "Summarize the key points and action items from the file or note I attach.",
  },
  {
    id: "draft-reply",
    icon: "square-pen",
    label: "Draft a clear reply",
    prompt: "Help me write a concise, thoughtful reply. Here is the message: ",
  },
  { id: "review-code", icon: "code", label: "Review or explain code", prompt: "Review this code and explain anything that looks off: " },
];

export function classifyAttachmentKind(name: string, mime?: string): "image" | "video" | "file" {
  const lower = name.toLowerCase();
  if (mime?.startsWith("image/") || /\.(png|jpe?g|gif|webp|svg|heic|heif|avif|bmp)$/.test(lower)) return "image";
  if (mime?.startsWith("video/") || /\.(mp4|mov|webm|mkv)$/.test(lower)) return "video";
  return "file";
}

function nonImageAttachmentIcon(att: ComposerAttachment) {
  let name: "loader" | "alert-circle" | "play" | "image-plus" | "file-code" | "file-text" = "file-text";
  let weight: "regular" | "duotone" = "duotone";
  let extraClass = "text-[var(--eh-text-muted)]";

  if (att.uploading) {
    name = "loader";
    weight = "regular";
    extraClass = "animate-spin";
  } else if (att.error) {
    name = "alert-circle";
    weight = "regular";
    extraClass = "text-[var(--eh-danger)]";
  } else if (att.kind === "video") {
    name = "play";
  } else if (att.kind === "image") {
    name = "image-plus";
  } else if (/\.(ts|tsx|js|jsx|mjs|cjs|rs|py|cs|go|json|html|css|sh|yml|yaml|toml)$/i.test(att.name)) {
    name = "file-code";
  }

  return <Icon name={name} weight={weight} className={cn("h-3.5 w-3.5", extraClass)} aria-hidden="true" />;
}

function resolveImageThumbSrc(attachment: ComposerAttachment): string | null {
  if (attachment.kind !== "image") return null;
  const isHeic = isHeicFile(attachment.name, attachment.mimeType);
  return attachment.previewUrl || (!isHeic ? attachment.uploaded?.url : null) || null;
}

function ComposerAttachmentItem({
  attachment,
  onRemove,
  onPreview,
}: {
  attachment: ComposerAttachment;
  onRemove: () => void;
  onPreview?: () => void;
}) {
  const thumbSrc = resolveImageThumbSrc(attachment);
  const [imgError, setImgError] = useState(false);

  useEffect(() => {
    setImgError(false);
  }, [thumbSrc]);

  const tooltipText = attachment.error
    ? `${attachment.name} — ${attachment.error}`
    : attachment.uploading
      ? `${attachment.name} (uploading…)`
      : attachment.name;

  if (attachment.kind === "image" && thumbSrc && !imgError) {
    return (
      <Tooltip content={tooltipText}>
        <div data-testid="composer-attachment-image" className="relative h-[68px] w-[68px] shrink-0">
          <button
            type="button"
            data-testid="composer-attachment-preview-trigger"
            aria-label={`Preview ${attachment.name}`}
            onClick={onPreview}
            className={cn(
              "relative block h-full w-full cursor-zoom-in overflow-hidden rounded-[10px] border bg-[var(--eh-surface-raised)] shadow-[var(--eh-shadow-xs)] transition-colors duration-150",
              attachment.error ? "border-[var(--eh-danger)]" : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
            )}
          >
            <img
              src={thumbSrc}
              alt={attachment.name}
              draggable={false}
              onError={() => setImgError(true)}
              className={cn("h-full w-full object-cover transition-opacity duration-150", attachment.uploading && "opacity-70")}
            />
            {attachment.uploading && (
              <div
                data-testid="attachment-uploading-overlay"
                className="pointer-events-none absolute inset-0 flex items-center justify-center bg-[var(--eh-overlay)]"
              >
                <Icon name="loader" className="h-4 w-4 animate-spin text-white" aria-hidden="true" />
                <span className="sr-only">Uploading {attachment.name}</span>
              </div>
            )}
            {!attachment.uploading && attachment.error && (
              <div
                data-testid="attachment-error-badge"
                className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center justify-center gap-0.5 bg-[var(--eh-danger)] px-1 py-0.5 text-micro font-semibold leading-none text-[var(--eh-on-status)]"
              >
                <Icon name="alert-circle" className="h-2.5 w-2.5" aria-hidden="true" />
                <span>Failed</span>
              </div>
            )}
          </button>
          <button
            type="button"
            aria-label={`Remove ${attachment.name}`}
            onClick={onRemove}
            className="absolute -top-1.5 -right-1.5 z-20 inline-flex h-5 w-5 items-center justify-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] text-[var(--eh-text-muted)] shadow-[var(--eh-shadow-sm)] transition-colors duration-150 hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)]"
          >
            <Icon name="x" weight="bold" className="h-2.5 w-2.5" aria-hidden="true" />
          </button>
        </div>
      </Tooltip>
    );
  }

  return (
    <Tooltip content={tooltipText}>
      <span data-testid="composer-attachment-file" className="inline-flex max-w-[240px]">
        <Chip
          leading={nonImageAttachmentIcon(attachment)}
          label={
            attachment.uploading ? `${attachment.name} (uploading…)` : attachment.error ? `${attachment.name} (failed)` : attachment.name
          }
          selected={attachment.uploading}
          onRemove={onRemove}
          removeLabel={`Remove ${attachment.name}`}
          className={cn(
            "max-w-full",
            attachment.error && "border-[var(--eh-danger)] bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]",
          )}
        />
      </span>
    </Tooltip>
  );
}

/**
 * The r20 2-zone card composer (a taller text zone on Ask Home) supporting integrated quote/attachment strip, auto-grow
 * textarea, inline runtime selector, dictation, and Queue/Interrupt toggle. A room's chat, a task's thread and a run on a
 * device all write in this one card; a `target` routes the words somewhere other than the room's own chat.
 */
export function Composer({
  roomId,
  roomName,
  isMac = false,
  isWorking,
  voiceSupported,
  variant = "compact",
  placeholder,
  inputRef,
  target,
}: ComposerProps) {
  const store = useWorkspaceStoreApi();
  const bridge = getDesktopBridge();
  const { pushToast } = useToast();

  const roomKey = roomId ?? -1;
  const roomDraft = useWorkspace((s) => s.drafts[roomKey] ?? "");
  const roomReplies = useWorkspace((s) => s.replyTargets[roomKey] ?? EMPTY_REPLIES);
  const roomAttachments = useWorkspace((s) => s.attachments[roomKey] ?? EMPTY_ATTACHMENTS);
  const roomSending = useWorkspace((s) => Boolean(s.sendingRooms[roomKey]));
  const busySendMode = useWorkspace((s) => s.busySendMode);
  const agentsRuntime = useAgentsRuntime();
  const teammateCtx = useSyncExternalStore(
    (listener) => (agentsRuntime ? agentsRuntime.subscribeTeammateChatContext(listener) : () => undefined),
    () => (agentsRuntime ? agentsRuntime.getTeammateChatContext(roomKey) : null),
    () => null,
  );
  const activeTeammateCtx = target ? null : teammateCtx;

  // One adapter for both: the room's own chat state, or the page's target.
  const draft = target ? target.draft : roomDraft;
  const replies = target ? EMPTY_REPLIES : roomReplies;
  const attachments = target ? target.attachments : roomAttachments;
  const sending = target ? target.sending : roomSending;
  const setDraft = (text: string) => (target ? target.onDraftChange(text) : store.getState().setDraft(roomKey, text));
  const attachFile = (data: Blob | Uint8Array, name: string, kind: "image" | "video" | "file", mimeType?: string) =>
    target ? target.onAttach(data, name, kind, mimeType) : store.getState().uploadAndAttach(roomKey, data, name, kind, mimeType);
  const removeAttachment = (id: string) => (target ? target.onRemoveAttachment(id) : store.getState().removeAttachment(roomKey, id));
  const send = () => {
    if (target) target.onSend();
    else
      store
        .getState()
        .sendMessage(roomKey)
        .catch(() => undefined);
  };
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const mirrorRef = useRef<HTMLDivElement | null>(null);
  const assignInput = (node: HTMLTextAreaElement | null) => {
    textareaRef.current = node;
    if (typeof inputRef === "function") inputRef(node);
    else if (inputRef && typeof inputRef === "object") (inputRef as { current: HTMLTextAreaElement | null }).current = node;
  };
  const mentions = useComposerMentions({ roomId, draft, setDraft, textareaRef });

  useLayoutEffect(() => {
    if (mirrorRef.current && textareaRef.current) {
      mirrorRef.current.scrollTop = textareaRef.current.scrollTop;
    }
  }, [draft, mentions.textDir]);

  // Dictation lands after a pause: read the newest draft then, not the one it started with.
  const latestDraftRef = useRef(draft);
  useEffect(() => {
    latestDraftRef.current = draft;
  }, [draft]);

  useEffect(() => {
    if (!activeTeammateCtx) return;
    const el = textareaRef.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [activeTeammateCtx]);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const mediaRecorderRef = useRef<MediaRecorder | null>(null);
  const mediaStreamRef = useRef<MediaStream | null>(null);
  const audioChunksRef = useRef<Blob[]>([]);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);

  const [previewAttachmentId, setPreviewAttachmentId] = useState<string | null>(null);
  const previewableImages = useMemo<PreviewableComposerImage[]>(() => {
    const list: PreviewableComposerImage[] = [];
    for (const att of attachments) {
      const src = resolveImageThumbSrc(att);
      if (src) list.push({ id: att.id, name: att.name, src, uploading: att.uploading, error: att.error ?? undefined });
    }
    return list;
  }, [attachments]);
  const activePreviewId =
    previewAttachmentId && previewableImages.some((img) => img.id === previewAttachmentId) ? previewAttachmentId : null;
  useEffect(() => {
    if (previewAttachmentId !== null && activePreviewId === null) setPreviewAttachmentId(null);
  }, [previewAttachmentId, activePreviewId]);

  const [recording, setRecording] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [recordSecs, setRecordSecs] = useState(0);

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const [sendMenuOpen, setSendMenuOpen] = useState(false);
  const [scheduled, setScheduled] = useState<ScheduledMessageItem[]>([]);
  const longPressRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const longPressFiredRef = useRef(false);
  const clearLongPress = () => {
    if (longPressRef.current !== null) clearTimeout(longPressRef.current);
    longPressRef.current = null;
  };
  useEffect(() => {
    if (target || roomId === null || connectionMode !== "live" || !store.getState().getClient()?.transport?.get) {
      setScheduled((prev) => (prev.length === 0 ? prev : []));
      return undefined;
    }
    let active = true;
    loadPhase5()
      .then((m) => m.fetchScheduledItems(store, roomId))
      .then((items) => {
        if (active) setScheduled(items);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [connectionMode, roomId, store, target]);
  const handleSendWithMode = (mode?: "interrupt" | "queue") => {
    if (target) target.onSend();
    else
      store
        .getState()
        .sendMessage(roomKey, mode)
        .catch(() => undefined);
  };
  const handleScheduleSend = (sendAt: string) => {
    if (target || roomId === null) return;
    loadPhase5()
      .then((m) => m.scheduleTalkSend(store, roomId, draft.trim(), attachments, sendAt, setScheduled, pushToast))
      .catch(() => undefined);
  };
  const handleCancelScheduled = (id: number) => {
    loadPhase5()
      .then((m) => m.cancelScheduledItem(store, id, () => setScheduled((p) => p.filter((i) => i.id !== id)), pushToast))
      .catch(() => undefined);
  };

  useEffect(() => {
    return () => {
      clearLongPress();
      if (timerRef.current !== null) clearInterval(timerRef.current);
      if (mediaRecorderRef.current && mediaRecorderRef.current.state !== "inactive") {
        mediaRecorderRef.current.stop();
      }
      mediaStreamRef.current?.getTracks().forEach((t) => t.stop());
    };
  }, []);

  const handleAttachButton = async () => {
    const picked = await bridge.files.pick({ multiple: true }).catch(() => []);
    if (picked.length > 0) {
      const contents = await Promise.all(picked.map((p) => bridge.files.readPicked(p.path).catch(() => null)));
      await Promise.all(
        contents
          .filter((c): c is NonNullable<typeof c> => Boolean(c))
          .map((content) =>
            attachFile(content.bytes, content.name, classifyAttachmentKind(content.name, content.mimeType), content.mimeType),
          ),
      );
      return;
    }
    fileInputRef.current?.click();
  };

  const handleWebFileInput = async (files: FileList | null) => {
    if (!files) return;
    await Promise.all(
      Array.from(files).map((file) => attachFile(file, file.name, classifyAttachmentKind(file.name, file.type), file.type || undefined)),
    );
  };

  const handlePaste = async (e: ClipboardEvent<HTMLDivElement>) => {
    const files = e.clipboardData?.files;
    if (!files || files.length === 0) return;
    e.preventDefault();
    await Promise.all(
      Array.from(files).map((file) => {
        const name = file.name || `pasted-${Date.now()}.png`;
        return attachFile(file, name, classifyAttachmentKind(name, file.type), file.type || "image/png");
      }),
    );
  };

  const startDictation = async () => {
    if (!voiceSupported) {
      pushToast({ title: "Voice dictation unavailable", description: "Server does not advertise speech transcription.", tone: "warn" });
      return;
    }
    if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      pushToast({ title: "Microphone unavailable", description: "Audio capture is unsupported in this runtime.", tone: "warn" });
      return;
    }
    try {
      const micStatus = await bridge.shell.requestMicrophone();
      if (micStatus === "denied" || micStatus === "restricted") {
        pushToast({
          title: "Microphone access denied",
          description: "Allow microphone access for OpenSecond in system privacy settings.",
          tone: "danger",
        });
        return;
      }
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      mediaStreamRef.current = stream;
      audioChunksRef.current = [];
      const recorder = new MediaRecorder(stream);
      mediaRecorderRef.current = recorder;
      recorder.ondataavailable = (evt) => {
        if (evt.data.size > 0) audioChunksRef.current.push(evt.data);
      };
      recorder.start();
      setRecordSecs(0);
      setRecording(true);
      timerRef.current = setInterval(() => setRecordSecs((s) => s + 1), 1000);
    } catch (err) {
      pushToast({
        title: "Microphone access denied",
        description: err instanceof Error ? err.message : "Could not open microphone",
        tone: "danger",
      });
    }
  };

  const cancelDictation = () => {
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
    if (mediaRecorderRef.current && mediaRecorderRef.current.state !== "inactive") {
      mediaRecorderRef.current.onstop = null;
      mediaRecorderRef.current.stop();
    }
    mediaStreamRef.current?.getTracks().forEach((t) => t.stop());
    mediaStreamRef.current = null;
    setRecording(false);
    setRecordSecs(0);
  };

  const finishDictation = () => {
    const recorder = mediaRecorderRef.current;
    if (!recorder) {
      cancelDictation();
      return;
    }
    if (timerRef.current !== null) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
    setRecording(false);
    setTranscribing(true);

    recorder.onstop = () => {
      const mime = recorder.mimeType || "audio/webm";
      const blob = new Blob(audioChunksRef.current, { type: mime });
      mediaStreamRef.current?.getTracks().forEach((t) => t.stop());
      mediaStreamRef.current = null;

      const ext = mime.includes("mp4") ? "m4a" : mime.includes("ogg") ? "ogg" : mime.includes("wav") ? "wav" : "webm";
      const st = store.getState().state;
      const hintWords = Array.from(
        new Set(
          [roomName, ...(st?.rooms?.map((r) => r.name) ?? []), ...(st?.projects?.slice(0, 12).map((p) => p.name) ?? [])]
            .map((w) => w.trim())
            .filter((w) => w.length >= 2 && w.length <= 40),
        ),
      ).slice(0, 20);

      store
        .getState()
        .transcribeAudio(blob, `dictation-${Date.now()}.${ext}`, hintWords)
        .then((transcript) => {
          const clean = transcript.trim();
          if (clean) {
            const cur = latestDraftRef.current;
            setDraft(cur ? `${cur.trimEnd()} ${clean}` : clean);
          }
        })
        .catch((err) => {
          pushToast({
            title: "Transcription failed",
            description: err instanceof Error ? err.message : "Speech recognition error",
            tone: "danger",
          });
        })
        .finally(() => setTranscribing(false));
    };
    recorder.stop();
  };

  const toggleBusyMode = () => {
    const next: BusySendMode = busySendMode === "queue" ? "interrupt" : "queue";
    store
      .getState()
      .setBusySendMode(next)
      .catch((err) => {
        pushToast({
          title: "Could not change send mode",
          description: err instanceof Error ? err.message : "Request failed",
          tone: "danger",
        });
      });
  };

  const handleStopTurn = () => {
    if (target) {
      target.onStop?.();
      return;
    }
    store
      .getState()
      .interruptTurn(roomKey)
      .catch((err) => {
        pushToast({
          title: "Could not stop turn",
          description: err instanceof Error ? err.message : "Request failed",
          tone: "danger",
        });
      });
  };

  const hasReadyUpload = attachments.some((a) => Boolean(a.uploaded));
  const uploadingAny = attachments.some((a) => a.uploading);
  const canSubmit = (draft.trim().length > 0 || hasReadyUpload || hasQuoteComment(replies)) && !sending && !uploadingAny;
  const submitLabel = !isWorking ? "Send" : busySendMode === "interrupt" ? "Interrupt & send" : "Queue";
  const stacked = variant === "stacked";
  const resolvedPlaceholder =
    placeholder ??
    (activeTeammateCtx
      ? activeTeammateCtx.kind === "adjust"
        ? `Tell ${roomName} what to adjust…`
        : `Tell ${roomName} who you need…`
      : isWorking
        ? "Add a follow-up…"
        : stacked
          ? "Work on anything"
          : mentions.canMention
            ? `Message ${roomName} · type @ to bring someone in`
            : `Message ${roomName}`);
  // A target without a way to stop keeps Send while its work runs.
  const canStop = isWorking && (!target || Boolean(target.onStop));

  const iconButtonClass =
    "inline-flex h-[32px] w-[32px] shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)] disabled:opacity-45";

  const attachButton = (
    <Tooltip content="Attach files">
      <button
        type="button"
        aria-label="Attach files"
        onClick={() => {
          handleAttachButton().catch(() => undefined);
        }}
        className={iconButtonClass}
      >
        <Icon name="plus" className="h-[20px] w-[20px]" aria-hidden="true" />
      </button>
    </Tooltip>
  );

  const templatesButton = (
    <DropdownMenu
      aria-label="Templates"
      side="top"
      items={COMPOSER_TEMPLATES.map((t) => ({
        id: t.id,
        label: t.label,
        icon: <Icon name={t.icon} className="h-4 w-4" />,
        onSelect: () => setDraft(t.prompt),
      }))}
      trigger={({ toggle, ...aria }) => (
        <Tooltip content="Templates">
          <button
            type="button"
            aria-label="Templates"
            data-testid="composer-templates"
            onClick={toggle}
            className={iconButtonClass}
            {...aria}
          >
            <Icon name="layout-grid" className="h-[20px] w-[20px]" aria-hidden="true" />
          </button>
        </Tooltip>
      )}
    />
  );

  // W4.3: in a chat with several teammates, @ brings someone in.
  const mentionButton = mentions.canMention ? (
    <Tooltip content="Mention a teammate">
      <button
        type="button"
        aria-label="Mention a teammate"
        data-testid="composer-mention"
        className={iconButtonClass}
        onClick={() => {
          const next = draft && !/\s$/.test(draft) ? `${draft} @` : `${draft}@`;
          setDraft(next);
          requestAnimationFrame(() => {
            const el = textareaRef.current;
            if (!el) return;
            el.focus();
            el.setSelectionRange(next.length, next.length);
            mentions.openAt(next, next.length);
          });
        }}
      >
        <Icon name="at-sign" className="h-[19px] w-[19px]" aria-hidden="true" />
      </button>
    </Tooltip>
  ) : null;

  const dictateButton = (
    <Tooltip content={transcribing ? "Transcribing…" : "Voice dictation"}>
      <button
        type="button"
        aria-label="Dictate"
        disabled={transcribing}
        onClick={() => {
          startDictation().catch(() => undefined);
        }}
        className={iconButtonClass}
      >
        {transcribing ? (
          <Icon name="loader" className="h-[20px] w-[20px] animate-spin" aria-hidden="true" />
        ) : (
          <Icon name="mic" className="h-[20px] w-[20px]" aria-hidden="true" />
        )}
      </button>
    </Tooltip>
  );

  const busyToggle = roomId !== null && (
    <>
      {isWorking && (
        <Tooltip
          content={
            busySendMode === "queue"
              ? "Queue next message behind turn (click for Interrupt)"
              : "Interrupt current turn when sending (click for Queue)"
          }
        >
          <button
            type="button"
            data-testid="busy-send-mode-toggle"
            aria-label={busySendMode === "interrupt" ? "Switch busy send mode to queue" : "Switch busy send mode to interrupt"}
            onClick={toggleBusyMode}
            className="inline-flex h-7 items-center gap-0.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-0.5 transition-colors duration-150 hover:border-[var(--eh-border)]"
          >
            <span
              className={cn(
                "inline-flex h-5.5 w-6 items-center justify-center rounded-full transition-colors duration-150",
                busySendMode === "queue" ? "bg-[var(--eh-control-fill)] text-[var(--eh-text)]" : "text-[var(--eh-text-faint)]",
              )}
            >
              <Icon name="list-end" className="h-3 w-3" aria-hidden="true" />
            </span>
            <span
              className={cn(
                "inline-flex h-5.5 w-6 items-center justify-center rounded-full transition-colors duration-150",
                busySendMode === "interrupt" ? "bg-[var(--eh-warn-soft)] text-[var(--eh-warn)]" : "text-[var(--eh-text-faint)]",
              )}
            >
              <Icon name="zap" weight={busySendMode === "interrupt" ? "fill" : "regular"} className="h-3 w-3" aria-hidden="true" />
            </span>
          </button>
        </Tooltip>
      )}

      {!isWorking && busySendMode === "interrupt" && (
        <Tooltip content="Busy mode: Interrupt (click to switch to Queue)">
          <button
            type="button"
            data-testid="busy-send-mode-toggle"
            aria-label="Busy mode: Interrupt, click to switch to Queue"
            onClick={toggleBusyMode}
            className="inline-flex h-7 w-7 items-center justify-center rounded-full text-[var(--eh-warn)] transition-colors duration-150 hover:bg-[var(--eh-warn-soft)]"
          >
            <Icon name="zap" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </Tooltip>
      )}
    </>
  );

  // One filled ink circle: Send at rest, a Stop square while the turn streams (unless a follow-up is typed).
  const primaryAction =
    canStop && !canSubmit ? (
      <Tooltip content="Stop current turn">
        <button
          type="button"
          data-testid="stop-turn-button"
          aria-label="Stop"
          onClick={handleStopTurn}
          className="inline-flex h-[32px] w-[32px] shrink-0 items-center justify-center rounded-full bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] transition-[opacity,transform] duration-150 hover:opacity-90 active:scale-[0.96]"
        >
          <Icon name="square" weight="fill" className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </Tooltip>
    ) : (
      <>
        {canStop && (
          <Tooltip content="Stop current turn">
            <button
              type="button"
              data-testid="stop-turn-button"
              aria-label="Stop"
              onClick={handleStopTurn}
              className="inline-flex h-[32px] w-[32px] shrink-0 items-center justify-center rounded-full border border-[var(--eh-border)] text-[var(--eh-text-muted)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
            >
              <Icon name="square" weight="fill" className="h-3 w-3" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
        <div className="relative inline-flex items-center">
          {!target && roomId !== null && canSubmit && (
            <button
              type="button"
              data-testid="send-options-trigger"
              aria-label="Send options"
              aria-expanded={sendMenuOpen}
              aria-haspopup="menu"
              onClick={() => setSendMenuOpen((v) => !v)}
              className="inline-flex h-6 w-6 items-center justify-center rounded-full text-[var(--eh-text-faint)] hover:bg-[var(--eh-hover)]"
            >
              <Icon name="chevron-down" className="h-3 w-3" aria-hidden="true" />
            </button>
          )}
          <Tooltip content={submitLabel}>
            <button
              type="button"
              data-testid="send-message-button"
              aria-label={submitLabel}
              disabled={!canSubmit}
              onContextMenu={(e) => {
                if (!target && roomId !== null && canSubmit) {
                  e.preventDefault();
                  setSendMenuOpen((v) => !v);
                }
              }}
              onPointerDown={(e) => {
                if (!target && roomId !== null && canSubmit && e.button === 0) {
                  longPressFiredRef.current = false;
                  longPressRef.current = setTimeout(() => {
                    longPressFiredRef.current = true;
                    setSendMenuOpen(true);
                  }, 450);
                }
              }}
              onPointerUp={clearLongPress}
              onPointerLeave={clearLongPress}
              onPointerCancel={clearLongPress}
              onClick={(e) => {
                if (longPressFiredRef.current) {
                  longPressFiredRef.current = false;
                  return;
                }
                if ((e.shiftKey || e.altKey) && !target && roomId !== null && canSubmit) {
                  e.preventDefault();
                  setSendMenuOpen((v) => !v);
                  return;
                }
                send();
              }}
              className={cn(
                "inline-flex h-[32px] w-[32px] shrink-0 items-center justify-center rounded-full transition-[opacity,transform,background-color] duration-150",
                canSubmit
                  ? "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] hover:bg-[var(--eh-cta-hover)] active:scale-[0.96]"
                  : "cursor-not-allowed bg-[var(--eh-surface-raised)] text-[var(--eh-text-faint)]",
              )}
            >
              {sending ? (
                <Icon name="loader" className="h-4 w-4 animate-spin" aria-hidden="true" />
              ) : isWorking && busySendMode === "interrupt" ? (
                <Icon name="zap" weight="fill" className="h-4 w-4" aria-hidden="true" />
              ) : (
                <Icon name="arrow-up" weight="bold" className="h-[18px] w-[18px]" aria-hidden="true" />
              )}
            </button>
          </Tooltip>
          {sendMenuOpen && (
            <Suspense fallback={null}>
              <LazySendOptionsPopover
                isBusy={isWorking}
                scheduled={scheduled}
                onSendWithMode={handleSendWithMode}
                onScheduleSend={handleScheduleSend}
                onCancelScheduled={handleCancelScheduled}
                onClose={() => setSendMenuOpen(false)}
              />
            </Suspense>
          )}
        </div>
      </>
    );

  const input = (
    <div className="eh-composer-editor relative min-w-0 flex-1">
      <div
        ref={mirrorRef}
        aria-hidden="true"
        dir={mentions.textDir}
        className={cn("eh-composer-mirror", stacked && "eh-composer-mirror-tall")}
      >
        {mentions.mirror}
      </div>
      <div className="sr-only" role="status" aria-live="polite" data-testid="composer-mention-live">
        {mentions.announcement}
      </div>
      <Textarea
        ref={assignInput}
        data-testid="composer-input"
        aria-label={target?.label ?? `Message ${roomName}`}
        placeholder={resolvedPlaceholder}
        rows={1}
        maxRows={8}
        dir={mentions.textDir}
        value={draft}
        onChange={(e) => {
          mentions.onChange(e.target.value, e.target.selectionStart);
        }}
        onPointerDown={() => mentions.onPointerDown()}
        onSelect={(e) => mentions.onSelect(e.currentTarget)}
        onMouseUp={(e) => mentions.onMouseUp(e.currentTarget)}
        onKeyUp={(e) => mentions.onKeyUp(e.currentTarget)}
        onCompositionStart={() => mentions.onCompositionStart()}
        onCompositionEnd={(e) => mentions.onCompositionEnd(e.currentTarget)}
        onCopy={(e) => mentions.onCopyCut(e, "copy")}
        onCut={(e) => mentions.onCopyCut(e, "cut")}
        onScroll={(e) => {
          if (mirrorRef.current) mirrorRef.current.scrollTop = e.currentTarget.scrollTop;
        }}
        onBlur={() => mentions.close()}
        onKeyDown={(e) => {
          mentions.onKeyDown(e);
        }}
        aria-expanded={mentions.open || undefined}
        aria-controls={mentions.open ? "composer-mention-listbox" : undefined}
        aria-activedescendant={mentions.open ? `composer-mention-opt-${mentions.activeIndex}` : undefined}
        onSubmitEnter={
          mentions.open
            ? undefined
            : () => {
                // A room's own send settles empty drafts and uploads itself; a target only hears a ready message.
                if (!target || canSubmit) send();
              }
        }
        className={cn(
          "eh-composer-input min-w-0 flex-1 gap-0 [&_textarea]:border-0 [&_textarea]:bg-transparent [&_textarea]:focus:ring-0",
          stacked && "eh-composer-tall",
        )}
      />
    </div>
  );

  return (
    <div
      onPaste={(e) => {
        handlePaste(e).catch(() => undefined);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && replies.length > 0 && !e.defaultPrevented) {
          e.preventDefault();
          e.stopPropagation();
          store.getState().clearReplyTargets(roomKey);
        }
      }}
      data-composer-variant={variant}
      className={cn("shrink-0", stacked ? "relative z-[1] w-full" : "bg-[var(--eh-bg)] px-4 pt-0 pb-[18px]")}
    >
      <input
        ref={fileInputRef}
        type="file"
        multiple
        aria-hidden="true"
        className="hidden"
        onChange={(e) => {
          const picked = e.target.files;
          handleWebFileInput(picked).catch(() => undefined);
          e.currentTarget.value = "";
        }}
      />

      {mentions.ask}
      {!target && scheduled.length > 0 && (
        <Suspense fallback={null}>
          <LazyScheduledMessagesTray items={scheduled} onCancel={handleCancelScheduled} />
        </Suspense>
      )}
      {/*
        Plane 2, a 2-zone card: a roomy auto-growing text zone over a quiet toolbar, a 1px heavy ring that turns
        focal while you write, a top highlight and a soft float lift. It grows to 8 lines, then scrolls.
      */}
      <div
        data-testid="composer-shell"
        className="eh-composer-plane group/composer relative mx-auto flex w-full max-w-column flex-col rounded-[var(--eh-radius-composer)] bg-[var(--eh-composer-bg)]"
      >
        {mentions.popup}
        {replies.length > 0 && (
          <div data-testid="composer-reply-strip" className="flex items-start gap-2 px-3 pt-3 pb-0.5">
            <div
              data-testid="composer-reply-list"
              className="flex min-w-0 flex-1 flex-nowrap items-stretch gap-2 overflow-x-auto pb-1 [scrollbar-width:thin]"
            >
              {replies.map((reply, index) => (
                <QuoteCard
                  key={`${reply.messageId}-${index}`}
                  text={reply.quotedExcerpt ?? reply.previewText}
                  surface="composer"
                  testId="composer-reply-chip"
                  comment={reply.comment}
                  onCommentChange={(comment) => store.getState().setReplyComment(roomKey, index, comment)}
                  onRemove={() => store.getState().removeReplyTarget(roomKey, index)}
                  removeLabel={replies.length > 1 ? `Remove quote ${index + 1}` : "Clear reply quote"}
                />
              ))}
            </div>
            {replies.length > 1 && (
              <button
                type="button"
                data-testid="composer-clear-all-quotes"
                aria-label="Clear all quotes"
                onClick={() => store.getState().clearReplyTargets(roomKey)}
                className="mt-0.5 shrink-0 rounded-full px-2 py-1 text-micro font-medium text-[var(--eh-text-faint)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
              >
                Clear
              </button>
            )}
          </div>
        )}

        {activeTeammateCtx && agentsRuntime && (
          <div
            data-testid="composer-teammate-context"
            className="flex items-center gap-1.5 px-4 pt-2.5 text-caption text-[var(--eh-text-faint)]"
          >
            {activeTeammateCtx.kind === "adjust" ? (
              <>
                Adjusting
                <agentsRuntime.BotIconMark
                  role={castRoleFor({ id: activeTeammateCtx.agentId ?? "", name: activeTeammateCtx.agentName ?? "" })}
                  size={15}
                />
                <b className="text-[var(--eh-text)]">{activeTeammateCtx.agentName ?? "Teammate"}</b>
              </>
            ) : (
              <b className="text-[var(--eh-text)]">New teammate</b>
            )}
            <span className="truncate">· {activeTeammateCtx.spaceName}</span>
            <button
              type="button"
              data-testid="composer-teammate-context-dismiss"
              aria-label="Clear teammate context"
              onClick={() => agentsRuntime.clearTeammateChatContext(roomKey)}
              className="ml-auto p-1 hover:text-[var(--eh-text)]"
            >
              <Icon name="x" className="h-3 w-3" aria-hidden="true" />
            </button>
          </div>
        )}

        {target && (target.hint || target.note || (target.queued ?? 0) > 0) && (
          <div
            data-testid="composer-target-hint"
            className="flex items-center gap-1.5 px-4 pt-2.5 text-caption text-[var(--eh-text-faint)]"
          >
            {target.hint && (
              <>
                <Icon name="reply" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span className="truncate">{target.hint}</span>
              </>
            )}
            {!target.hint && target.note && (
              <>
                <span aria-hidden="true" className="h-[5px] w-[5px] shrink-0 rounded-full bg-[var(--eh-text-muted)]" />
                <span className="truncate text-[var(--eh-text-muted)]">{target.note}</span>
              </>
            )}
            {(target.queued ?? 0) > 0 && <span className="ml-auto shrink-0 tabular-nums">{target.queued} queued</span>}
          </div>
        )}

        {attachments.length > 0 && (
          <div data-testid="composer-attachments-strip" className="flex flex-wrap items-center gap-2 px-3.5 pt-2.5 pb-1">
            {attachments.map((att) => (
              <ComposerAttachmentItem
                key={att.id}
                attachment={att}
                onRemove={() => removeAttachment(att.id)}
                onPreview={() => setPreviewAttachmentId(att.id)}
              />
            ))}
          </div>
        )}

        {recording ? (
          <div data-testid="dictation-recording-bar" className="flex items-center justify-between gap-3 px-4 py-3.5">
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Cancel dictation"
              icon={<Icon name="x" className="h-4 w-4" />}
              onClick={cancelDictation}
            />
            <div className="flex items-center gap-2 text-list font-medium text-[var(--eh-danger)]">
              <span className="h-2 w-2 animate-pulse rounded-full bg-[var(--eh-danger)]" />
              <span>Recording</span>
              <span className="font-mono tabular-nums">
                {Math.floor(recordSecs / 60)}:{String(recordSecs % 60).padStart(2, "0")}
              </span>
            </div>
            <Button size="sm" variant="primary" iconLeft={<Icon name="check" className="h-3.5 w-3.5" />} onClick={finishDictation}>
              Transcribe
            </Button>
          </div>
        ) : (
          <>
            {/* Zone 1: the roomy text zone. */}
            {input}
            {/* Zone 2: attach, templates and @ on the left; model, context, queue mode, dictation and the action on the right. */}
            <div className="flex items-center gap-1 px-2.5 pt-1 pb-2.5">
              {attachButton}
              {!target && templatesButton}
              {!target && mentionButton}
              {!target && roomId !== null && <PluginSlot slot="composer_action" inline context={{ roomId, roomName, isWorking, draft }} />}
              <span className="flex-1" />
              {roomId !== null && (
                // At rest the toolbar is as quiet as W1 draws it; the model and context show while you write or point at it.
                <span
                  data-testid="composer-runtime"
                  className="flex items-center gap-1 opacity-0 transition-opacity duration-150 group-focus-within/composer:opacity-100 group-hover/composer:opacity-100 focus-within:opacity-100"
                >
                  <RuntimeCapsule roomId={roomId} isMac={isMac} variant="inline" popoverSide="top" />
                  <ContextIndicator roomId={roomId} />
                </span>
              )}
              {busyToggle}
              {dictateButton}
              {primaryAction}
            </div>
          </>
        )}
      </div>
      {mentions.dialogs}
      {activePreviewId !== null && (
        <Suspense fallback={null}>
          <LazyComposerImageLightbox
            images={previewableImages}
            activeId={activePreviewId}
            onSelect={setPreviewAttachmentId}
            onClose={() => setPreviewAttachmentId(null)}
            onRemove={(id) => {
              removeAttachment(id);
              setPreviewAttachmentId(null);
            }}
          />
        </Suspense>
      )}
    </div>
  );
}
