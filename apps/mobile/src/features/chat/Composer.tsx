import {
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentRef,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from "react";
import * as Haptics from "expo-haptics";
import {
  ActivityIndicator,
  Image,
  Linking,
  Text as NativeText,
  Pressable,
  ScrollView,
  StyleSheet,
  TextInput,
  View,
  type TextInputSelectionChangeEvent,
} from "react-native";
import * as RN from "react-native";
import type { ClientKernel } from "@opensecond/client-kernel";
import type { ScheduledMessageItem, SendOption } from "@opensecond/client-sync/scheduledAndGestures";
import type { BusySendMode, ChatFile, ChatQuote } from "@/api";
import { inBackground } from "@/log";
import { PluginSlot } from "@/plugins/PluginSlot";
import { monoFont, useTheme } from "@/theme";
import { ActionSheet, GlassPill, Icon, Text, castRoleFor, mentionTagColor, type IconName, type MentionChipRole } from "@/ui";
import { appendSaid, busySendHint, composerActions, sendAction, slashMatches, slopFor, type SlashShortcut } from "./composerText";
import {
  LazyAgentsMentionList,
  RTL_RE,
  applyMentionTextChange,
  findMentionSpans,
  formatMentionToken,
  insertMention,
  mentionAt,
  mentionDirection,
  prepareMentionTextForSend,
  snapSelectionOutsideMentions,
  tidyMentionText,
  type MentionCandidate,
} from "@/plugins/agents/mentionsBridge";
import { errorBannerSurfaceStyle, sendButtonTone, uploadStripSurfaceStyle } from "./composerSurface";
import { ComposerImageLightbox } from "./ComposerImageLightbox";
import { QuoteView } from "./QuoteView";
import { ScheduledMessagesBar, SendOptionsSheet } from "./SendOptionsSheet";
import type { Upload } from "./uploads";
import { useDictation } from "./useDictation";
import { useUploads, type UploadError } from "./useUploads";
import { ListeningPill, VoiceBar } from "./VoiceBar";

export type { SlashShortcut } from "./composerText";

const useIsomorphicLayoutEffect = typeof window !== "undefined" ? useLayoutEffect : useEffect;

export interface ComposerProps {
  /** What's typed, held by the screen: a starter or a "talk about this" can write into it. */
  text: string;
  setText: Dispatch<SetStateAction<string>>;
  inputRef?: RefObject<ComponentRef<typeof TextInput> | null>;
  placeholder: string;
  /** You're answering this message: quoted above the box until you send. */
  replying?: ChatQuote | null;
  onUnquote?: () => void;
  /** Stacked quotes/replies queued above the box until sent. */
  quotes?: readonly ChatQuote[];
  onRemoveQuote?: (index: number) => void;
  onClearQuotes?: () => void;
  /** Optional persisted server-uploaded attachments carried in the SQLite room draft. */
  draftAttachments?: readonly ChatFile[];
  onDraftAttachmentsChange?: (files: readonly ChatFile[]) => void;
  /** The server can turn speech into text. */
  dictation?: boolean;
  /** OpenSecond is answering: with nothing typed, the button stops it. */
  working?: boolean;
  /** Keep Stop visible beside Send once there is text while working (used in thread chats). */
  keepStopVisible?: boolean;
  /** Configured behavior when sending while working (`queue` vs `interrupt`). */
  busySendMode?: BusySendMode;
  onStop?: () => void;
  stopLabel?: string;
  /** A send that reports whether it went: the words and files stay in the box until it did. */
  onSend: (text: string, files: ChatFile[]) => void | Promise<boolean>;
  disabled?: boolean;
  /**
   * The box is laid out but not shown (the screen keeps it at opacity 0 until the room's first data, to know its height).
   * Its glass is made again when it's shown: see the field below.
   */
  hidden?: boolean;
  /**
   * A session's turn runs: Stop always shows, and once something is typed, two equal buttons say what sending does:
   * Queue (it runs after this turn) or Send now (the turn stops, then yours runs).
   */
  turn?: TurnSend | null;
  /** Shortcuts offered while the words are a "/" and the start of one: picking it writes its words in. */
  slash?: readonly SlashShortcut[];
  /** Offers Quick note beside the attachments in the + sheet: a thought for your diary, not a message. */
  onQuickNote?: () => void;
  /** The `@` typeahead's names for what follows the `@` being typed; none: no typeahead. */
  mentionables?: (query: string) => readonly MentionCandidate[];
  /** Notified whenever the active `@` query changes (null when closed), for live `/mention-candidates` fetching. */
  onMentionQueryChange?: (query: string | null) => void;
  /** A name picked from outside the Scope (one of the Space's other Agents): asked about before it's added. */
  onMentionOutside?: (candidate: MentionCandidate) => void;
  /** In a Thread or Task: `Invite someone outside…` closes the typeahead's list. */
  onInviteOutside?: () => void;
  /** Opens the zero-form `+ New bot` hatching sheet from the `@` mention footer. */
  onNewBot?: () => void;
  /** Scheduled delivery callback invoked when the user picks "Tonight" from the send options sheet. */
  onScheduleSend?: (sendAt: string) => void;
  /** Busy send mode override invoked when picking "Now" (interrupt) or "After this one" (queue). */
  onSendWithMode?: (mode: "interrupt" | "queue") => void;
  /** Pending scheduled messages displayed in a compact tray above the composer. */
  scheduledMessages?: ScheduledMessageItem[];
  /** Cancels a pending scheduled message by id. */
  onCancelScheduled?: (id: number) => void;
  /** Opens the iOS-only in-app keyboard-slot photo gallery when provided. */
  onOpenGallery?: () => void;
  /** Local photo URIs picked from the iOS in-app gallery to feed into the upload pipeline. */
  pendingPhotoUris?: readonly string[];
  /** Called after `pendingPhotoUris` have been handed to the upload pipeline. */
  onConsumedPendingPhotoUris?: () => void;
  /** Optional context passed to `composer_action` extension slot plugins. */
  slotContext?: Readonly<Record<string, unknown>>;
  /** Optional client kernel override for testing. */
  kernel?: ClientKernel;
}

/** What a running turn's composer does with a message, and its Stop. */
export interface TurnSend {
  onQueue: (text: string, files: ChatFile[]) => Promise<boolean>;
  onSendNow: (text: string, files: ChatFile[]) => Promise<boolean>;
  onStop: () => void;
}

/**
 * The message box as the frames float it: one 54pt glass capsule that grows with the words, + on its left, and on its
 * right dictation (start typing, then switch to speaking), then a round button: the sun with something to send, ink to
 * stop OpenSecond while it answers, a quiet edged disc with nothing typed. While you dictate the capsule turns into the
 * recording bar (× · waveform · clock · ↑) under a Listening pill. No band of its own around it.
 */
export function Composer({
  text,
  setText,
  inputRef,
  placeholder,
  replying,
  onUnquote,
  quotes,
  onRemoveQuote,
  onClearQuotes,
  draftAttachments,
  onDraftAttachmentsChange,
  dictation = false,
  working = false,
  keepStopVisible = false,
  busySendMode = "queue",
  onStop,
  stopLabel = "Stop OpenSecond",
  onSend,
  disabled = false,
  hidden = false,
  turn = null,
  slash = [],
  onQuickNote,
  mentionables,
  onMentionQueryChange,
  onMentionOutside,
  onInviteOutside,
  onNewBot,
  onScheduleSend,
  onSendWithMode,
  scheduledMessages,
  onCancelScheduled,
  onOpenGallery,
  pendingPhotoUris,
  onConsumedPendingPhotoUris,
  slotContext,
  kernel,
}: ComposerProps) {
  const { colors, scheme, spacing } = useTheme();
  const resolvedScheme: "light" | "dark" = scheme === "dark" ? "dark" : "light";
  const [attaching, setAttaching] = useState(false);
  const [sendOptionsOpen, setSendOptionsOpen] = useState(false);
  const [previewUploadId, setPreviewUploadId] = useState<string | null>(null);
  const localInputRef = useRef<ComponentRef<typeof TextInput> | null>(null);
  const assignInputRef = useCallback(
    (node: ComponentRef<typeof TextInput> | null) => {
      localInputRef.current = node;
      if (inputRef) inputRef.current = node;
    },
    [inputRef],
  );
  const caretRef = useRef(text.length);
  const [caret, setCaret] = useState(text.length);
  const [syncedInput, setSyncedInput] = useState<{ text: string; rev: number; tick: number }>({
    text,
    rev: 0,
    tick: 0,
  });
  const targetSyncTickRef = useRef(0);
  const committedSyncTickRef = useRef(0);
  const pendingOutOfBandEchoRef = useRef<{ rawNext: string; tick: number } | null>(null);
  const pendingNativeSelectionRef = useRef<[number, number] | null>(null);
  const prevSelRef = useRef<[number, number] | null>(null);
  const autoSpacePosRef = useRef<number | null>(null);
  const lastActionRef = useRef<"init" | "type" | "pick" | "del" | "move">("init");
  const pendingSelectionRef = useRef<number | null>(null);
  const [canShowMentions, setCanShowMentions] = useState(false);
  const [inputWidth, setInputWidth] = useState(0);
  const pixelRatio = "PixelRatio" in RN ? (RN.PixelRatio as { getFontScale?: () => number } | undefined) : undefined;
  const fontScale = typeof pixelRatio?.getFontScale === "function" ? pixelRatio.getFontScale() : 1;
  const keepTogether = useCallback(
    (name: string) => {
      if (inputWidth <= 0) return name.length < 25;
      return `@${name}`.length * 16.5 * fontScale * 0.56 <= inputWidth - 10;
    },
    [inputWidth, fontScale],
  );
  const announce = useCallback((message: string) => {
    const a11y =
      "AccessibilityInfo" in RN ? (RN.AccessibilityInfo as { announceForAccessibility?: (msg: string) => void } | undefined) : undefined;
    a11y?.announceForAccessibility?.(message);
  }, []);
  const uploads = useUploads();
  useEffect(() => {
    if (!pendingPhotoUris || pendingPhotoUris.length === 0) return;
    uploads.addFromUris?.(pendingPhotoUris);
    onConsumedPendingPhotoUris?.();
  }, [pendingPhotoUris, onConsumedPendingPhotoUris, uploads]);
  const seenUploadUrls = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (!onDraftAttachmentsChange || uploads.files.length === 0) return;
    const additions = uploads.files.filter((f) => !seenUploadUrls.current.has(f.url));
    if (additions.length === 0) return;
    for (const f of additions) seenUploadUrls.current.add(f.url);
    const existing = draftAttachments ?? [];
    const existingUrls = new Set(existing.map((f) => f.url));
    const next = [...existing, ...additions.filter((f) => !existingUrls.has(f.url))];
    if (next.length !== existing.length) onDraftAttachmentsChange(next);
  }, [draftAttachments, onDraftAttachmentsChange, uploads.files]);
  const mergedFiles = useMemo(() => {
    const out = [...(draftAttachments ?? [])];
    const seen = new Set(out.map((f) => f.url));
    for (const file of uploads.files) {
      if (!seen.has(file.url)) {
        seen.add(file.url);
        out.push(file);
      }
    }
    return out;
  }, [draftAttachments, uploads.files]);
  const imageUploads = useMemo(() => uploads.uploads.filter((u) => u.kind === "image"), [uploads.uploads]);
  const activePreviewId = previewUploadId && imageUploads.some((u) => u.id === previewUploadId) ? previewUploadId : null;
  const removeUpload = uploads.remove;
  const handleRemoveUpload = useCallback(
    (id: string) => {
      removeUpload(id);
      setPreviewUploadId((cur) => (cur === id ? null : cur));
    },
    [removeUpload],
  );
  const voice = useDictation(useCallback((said: string) => setText((typed) => appendSaid(typed, said)), [setText]));
  const action = sendAction({
    text,
    files: mergedFiles.length,
    sending: uploads.sending,
    working: (working && onStop !== undefined) || turn !== null,
  });
  // A turn runs and something is typed: the round button gives way to Stop, Queue and Send now under the box.
  const shortcuts = slashMatches(text, slash);
  const allCandidates = useMemo(() => (mentionables ? mentionables("") : []), [mentionables]);
  const mentionSpans = useMemo(() => (mentionables ? findMentionSpans(text, allCandidates) : []), [mentionables, text, allCandidates]);
  const inputText = mentionables ? syncedInput.text : text;
  const inputSpans = useMemo(
    () => (mentionables ? findMentionSpans(inputText, allCandidates) : []),
    [mentionables, inputText, allCandidates],
  );
  const inputDir = useMemo(() => mentionDirection(inputText, inputSpans), [inputText, inputSpans]);
  const typing = mentionables && canShowMentions ? mentionAt(text, Math.min(caret, text.length), allCandidates) : null;
  const typingQuery = typing?.query ?? null;
  useEffect(() => {
    onMentionQueryChange?.(typingQuery);
  }, [onMentionQueryChange, typingQuery]);
  const mentions = typing && mentionables ? mentionables(typing.query) : [];

  // Keep external text changes (room switch, starter tap, route draft, dictation) mirrored into `syncedInput`
  // only when no `onChange` DefaultLane commit is in flight so children and `mostRecentEventCount` stay batched.
  useEffect(() => {
    if (!mentionables) return;
    if (syncedInput.tick < targetSyncTickRef.current) return;
    setSyncedInput((prev) => (prev.text === text ? prev : { text, rev: prev.rev, tick: prev.tick }));
  }, [mentionables, text, syncedInput.tick]);

  useEffect(() => {
    if (!mentionables || !text || allCandidates.length === 0) return;
    if (syncedInput.tick < targetSyncTickRef.current) return;
    const curCaret = Math.min(caretRef.current, text.length);
    const tidied = tidyMentionText(text, allCandidates, curCaret, keepTogether);
    if (tidied.text !== text) {
      caretRef.current = tidied.caret;
      setCaret(tidied.caret);
      prevSelRef.current = [tidied.caret, tidied.caret];
      setSyncedInput((prev) => ({ text: tidied.text, rev: prev.rev, tick: prev.tick }));
      setText(tidied.text);
    }
  }, [mentionables, text, allCandidates, keepTogether, setText, syncedInput.tick]);

  const setNativeSelection = useCallback((start: number, end = start) => {
    const apply = () => {
      localInputRef.current?.setSelection?.(start, end);
      if (start === end && pendingSelectionRef.current === end) {
        pendingSelectionRef.current = null;
      }
    };
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(apply);
    else setTimeout(apply, 0);
  }, []);

  useIsomorphicLayoutEffect(() => {
    committedSyncTickRef.current = syncedInput.tick;
    if (pendingOutOfBandEchoRef.current && syncedInput.tick >= pendingOutOfBandEchoRef.current.tick) {
      pendingOutOfBandEchoRef.current = null;
    }
    if (syncedInput.tick < targetSyncTickRef.current) return;
    const pendingSel = pendingNativeSelectionRef.current;
    if (pendingSel) {
      pendingNativeSelectionRef.current = null;
      setNativeSelection(pendingSel[0], pendingSel[1]);
    }
  }, [syncedInput.tick, syncedInput.text, syncedInput.rev, setNativeSelection]);

  const handleSelectionChange = (e: TextInputSelectionChangeEvent) => {
    if (!mentionables) return;
    const { start, end } = e.nativeEvent.selection;
    if (pendingSelectionRef.current !== null) {
      if (start === end && end === pendingSelectionRef.current) {
        pendingSelectionRef.current = null;
      } else if (start === end) {
        // Ignore stale pre-update selection events emitted right after picking a mention or out-of-band edit.
        return;
      } else {
        pendingSelectionRef.current = null;
      }
    }
    const snapped = snapSelectionOutsideMentions(start, end, prevSelRef.current, mentionSpans);
    if (snapped.snapped) {
      caretRef.current = snapped.end;
      setCaret(snapped.end);
      prevSelRef.current = [snapped.start, snapped.end];
      setNativeSelection(snapped.start, snapped.end);
      return;
    }
    const prev = prevSelRef.current;
    const moved = !prev || prev[0] !== snapped.start || prev[1] !== snapped.end;
    if (moved) {
      if (autoSpacePosRef.current !== null && autoSpacePosRef.current !== snapped.end) {
        autoSpacePosRef.current = null;
      }
      if (lastActionRef.current !== "type" && lastActionRef.current !== "pick") {
        lastActionRef.current = "move";
        setCanShowMentions(false);
      } else if (lastActionRef.current === "type" && snapped.end !== caretRef.current) {
        lastActionRef.current = "move";
        setCanShowMentions(false);
      }
    }
    caretRef.current = snapped.end;
    setCaret(snapped.end);
    prevSelRef.current = [snapped.start, snapped.end];
  };

  const handleChangeText = (next: string) => {
    const isGrowingOrEditing = next.length >= text.length;
    if (!mentionables) {
      pendingSelectionRef.current = null;
      lastActionRef.current = isGrowingOrEditing ? "type" : "del";
      setCanShowMentions(isGrowingOrEditing);
      caretRef.current = next.length;
      setCaret(next.length);
      autoSpacePosRef.current = null;
      setText(next);
      return;
    }
    // iOS multiline Fabric emits a second `onChange` from `textViewDidChangeSelection` with the exact same
    // pre-rewrite text before React commits an out-of-band edit; ignore that echo so it can't overwrite `syncedInput`,
    // clear `pendingSelectionRef`, or advance `targetSyncTickRef`.
    const pendingEcho = pendingOutOfBandEchoRef.current;
    if (pendingEcho && committedSyncTickRef.current < pendingEcho.tick && next === pendingEcho.rawNext) {
      return;
    }
    pendingSelectionRef.current = null;
    // Defer the `<TextInput>` children update onto React's DefaultLane (`setSyncedInput`) so Fabric commits it
    // together with `InternalTextInput`'s `setMostRecentEventCount` rather than on Zustand's SyncLane.
    const nextTick = targetSyncTickRef.current + 1;
    targetSyncTickRef.current = nextTick;
    if (allCandidates.length === 0) {
      pendingOutOfBandEchoRef.current = null;
      lastActionRef.current = isGrowingOrEditing ? "type" : "del";
      setCanShowMentions(isGrowingOrEditing);
      caretRef.current = next.length;
      setCaret(next.length);
      autoSpacePosRef.current = null;
      setSyncedInput((prev) => ({ text: next, rev: prev.rev, tick: nextTick }));
      setText(next);
      return;
    }
    const result = applyMentionTextChange(text, next, allCandidates, autoSpacePosRef.current, keepTogether);
    pendingOutOfBandEchoRef.current = result.changedOutOfBand ? { rawNext: next, tick: nextTick } : null;
    if (result.removedNames.length > 0) {
      announce(`${result.removedNames.join(", ")} removed`);
    }
    const shouldShow = result.removedNames.length === 0 && next.length >= text.length;
    lastActionRef.current = shouldShow ? "type" : "del";
    setCanShowMentions(shouldShow);
    caretRef.current = result.selection;
    setCaret(result.selection);
    prevSelRef.current = [result.selection, result.selection];
    autoSpacePosRef.current = result.autoSpacePos;
    if (result.changedOutOfBand) {
      pendingSelectionRef.current = result.selection;
      pendingNativeSelectionRef.current = [result.selection, result.selection];
    }
    setSyncedInput((prev) => ({
      text: result.text,
      rev: result.changedOutOfBand && result.text === prev.text && result.text.length > 0 ? prev.rev + 1 : prev.rev,
      tick: nextTick,
    }));
    setText(result.text);
  };

  const inlineMentionNodes = useMemo(() => {
    if (!mentionables || inputText.length === 0) return undefined;
    // Flip fragment count on odd `rev` so Fabric's `isContentEqual` still re-applies `_setAttributedString:`
    // when an out-of-band normalization resolves back to the same string as the previous commit.
    const splitFirst = syncedInput.rev % 2 === 1;
    let didSplit = false;
    const renderRun = (slice: string, keyPrefix: string, color: string, split: boolean) => {
      if (!split) return slice;
      return (
        <>
          <NativeText key={`${keyPrefix}-a`} style={{ color }}>
            {slice.slice(0, 1)}
          </NativeText>
          <NativeText key={`${keyPrefix}-b`} style={{ color }}>
            {slice.slice(1)}
          </NativeText>
        </>
      );
    };
    if (inputSpans.length === 0) {
      return (
        <NativeText style={{ color: colors.text }}>
          {renderRun(inputText, "p-0", colors.text, splitFirst && inputText.length >= 2)}
        </NativeText>
      );
    }
    const nodes: React.ReactNode[] = [];
    let cursor = 0;
    for (let i = 0; i < inputSpans.length; i += 1) {
      const span = inputSpans[i]!;
      if (span.start > cursor) {
        const plain = inputText.slice(cursor, span.start);
        const shouldSplit = splitFirst && !didSplit && plain.length >= 2;
        if (shouldSplit) didSplit = true;
        nodes.push(
          <NativeText key={`p-${cursor}`} style={{ color: colors.text }}>
            {renderRun(plain, `p-${cursor}`, colors.text, shouldSplit)}
          </NativeText>,
        );
      }
      const role: MentionChipRole =
        span.candidate.kind === "person" ? "human" : castRoleFor({ id: span.candidate.id, name: span.candidate.name });
      const tagColor = mentionTagColor(role, resolvedScheme);
      const tokenText = inputText.slice(span.start, span.end);
      const shouldSplitTag = splitFirst && !didSplit && tokenText.length >= 2;
      if (shouldSplitTag) didSplit = true;
      nodes.push(
        <NativeText key={`m-${span.start}`} testID="composer-inline-mention" style={{ color: tagColor }}>
          {renderRun(tokenText, `m-${span.start}`, tagColor, shouldSplitTag)}
        </NativeText>,
      );
      cursor = span.end;
    }
    if (cursor < inputText.length) {
      const tail = inputText.slice(cursor);
      const shouldSplitTail = splitFirst && !didSplit && tail.length >= 2;
      if (shouldSplitTail) didSplit = true;
      nodes.push(
        <NativeText key={`p-${cursor}`} style={{ color: colors.text }}>
          {renderRun(tail, `p-${cursor}`, colors.text, shouldSplitTail)}
        </NativeText>,
      );
    }
    return <NativeText style={{ color: colors.text }}>{nodes}</NativeText>;
  }, [mentionables, inputText, inputSpans, syncedInput.rev, colors.text, resolvedScheme]);
  // A shortcut being picked isn't a message yet: Queue and Send now wait for it, and Stop stays.
  const choosing = turn !== null && action === "send" && shortcuts.length === 0;
  const stopOnly = turn !== null && (action === "stop" || (action === "send" && shortcuts.length > 0));
  const dualActions = composerActions({
    text: inputText,
    files: mergedFiles.length,
    sending: uploads.sending,
    working: working && onStop !== undefined,
    keepStopVisible,
  });
  const showDualStopAndSend = turn === null && keepStopVisible && working && dualActions.showSend;
  const workingHint = action === "send" && !turn && !keepStopVisible ? busySendHint(working, busySendMode) : undefined;
  const activeQuotes: readonly ChatQuote[] = quotes !== undefined ? quotes : replying ? [replying] : [];

  const send = (how: "send" | "queue" | "now" = "send") => {
    if (action === "stop") {
      (turn?.onStop ?? onStop)?.();
      return;
    }
    if (action !== "send") return;
    const words = mentionables ? prepareMentionTextForSend(text, allCandidates) : text.trim();
    const sentIds = uploads.uploads.filter((u) => u.status === "sent").map((u) => u.id);
    // Only what went: words typed and files picked while a slow send was on its way stay in the box.
    const clear = () => {
      setText((now) => {
        const next = (mentionables ? prepareMentionTextForSend(now, allCandidates) : now.trim()) === words ? "" : now;
        if (mentionables && next === "") {
          setSyncedInput((prev) => ({ text: "", rev: prev.rev, tick: prev.tick }));
        }
        return next;
      });
      lastActionRef.current = "init";
      setCanShowMentions(false);
      pendingSelectionRef.current = null;
      pendingOutOfBandEchoRef.current = null;
      caretRef.current = 0;
      setCaret(0);
      prevSelRef.current = [0, 0];
      autoSpacePosRef.current = null;
      localInputRef.current?.clear?.();
      sentIds.forEach(uploads.remove);
      onDraftAttachmentsChange?.([]);
      voice.discard();
    };
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "Composer: haptic");
    const sent =
      how === "queue" && turn
        ? turn.onQueue(words, mergedFiles)
        : how === "now" && turn
          ? turn.onSendNow(words, mergedFiles)
          : onSend(words, mergedFiles);
    if (sent instanceof Promise)
      inBackground(
        sent.then((ok) => ok && clear()),
        "Composer: send",
      );
    else clear();
  };

  const handleOpenSendOptions = useCallback(() => {
    if (disabled || action !== "send") return;
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "Composer: send options haptic");
    setSendOptionsOpen(true);
  }, [disabled, action]);

  const handleSelectSendOption = (option: SendOption) => {
    if (option.id === "tonight" && option.sendAt) {
      onScheduleSend?.(option.sendAt);
      return;
    }
    if (option.id === "after_this") {
      if (onSendWithMode) {
        onSendWithMode("queue");
        return;
      }
      send(turn ? "queue" : "send");
      return;
    }
    if (option.mode === "interrupt" && onSendWithMode) {
      onSendWithMode("interrupt");
      return;
    }
    send(turn && option.mode === "interrupt" ? "now" : "send");
  };

  return (
    <View style={[styles.dock, { gap: spacing.xs + 2 }]}>
      {scheduledMessages && scheduledMessages.length > 0 && onCancelScheduled ? (
        <ScheduledMessagesBar items={scheduledMessages} onCancel={onCancelScheduled} />
      ) : null}
      {shortcuts.length > 0 && (
        <Shortcuts
          items={shortcuts}
          onPick={(s) => {
            if (mentionables) {
              setSyncedInput((prev) => ({ text: s.text, rev: prev.rev, tick: prev.tick }));
            }
            setText(s.text);
          }}
        />
      )}
      {typing && (mentions.length > 0 || onInviteOutside || onNewBot) && (
        <Suspense fallback={null}>
          <LazyAgentsMentionList
            items={mentions}
            onPick={(c) => {
              lastActionRef.current = "pick";
              setCanShowMentions(false);
              setText((now) => {
                const curCaret = Math.min(caretRef.current, now.length);
                const at = mentionAt(now, curCaret, allCandidates);
                if (!at) return now;
                const token = formatMentionToken(c.name, {
                  keepTogether: keepTogether(c.name),
                  rtl: RTL_RE.test(now),
                });
                const updated = insertMention(now, at.start, token, curCaret);
                const rawNextCaret = at.start + token.length + 1;
                const tidied = tidyMentionText(updated, allCandidates, rawNextCaret, keepTogether);
                caretRef.current = tidied.caret;
                setCaret(tidied.caret);
                prevSelRef.current = [tidied.caret, tidied.caret];
                autoSpacePosRef.current = tidied.caret;
                pendingSelectionRef.current = tidied.caret;
                pendingOutOfBandEchoRef.current = null;
                setSyncedInput((prev) => ({ text: tidied.text, rev: prev.rev, tick: prev.tick }));
                setNativeSelection(tidied.caret, tidied.caret);
                return tidied.text;
              });
              announce(`${c.name} tagged`);
              if (!c.here) onMentionOutside?.(c);
            }}
            onInviteOutside={onInviteOutside}
            onNewBot={onNewBot}
          />
        </Suspense>
      )}
      {uploads.uploads.length > 0 && (
        <UploadStrip uploads={uploads.uploads} onRemove={handleRemoveUpload} onPreviewImage={setPreviewUploadId} />
      )}
      {voice.error && <ErrorLine text={voice.error} onHide={voice.clearError} />}
      {uploads.error && <ErrorLine text={uploads.error.text} onHide={uploads.clearError} settings={uploads.error.settings} />}
      {voice.listening ? <ListeningPill /> : null}
      {workingHint ? (
        <View style={styles.hintRow}>
          <View style={[styles.hintPill, { backgroundColor: colors.surfaceRaised, borderColor: colors.border }]}>
            <Text variant="caption" tone="secondary" weight="500">
              {workingHint}
            </Text>
          </View>
        </View>
      ) : null}
      {/* Liquid Glass made while the box is at opacity 0 may never draw: UIKit skips the effect at low opacity, and
          expo-glass-effect's wait for visibility doesn't always put it back. The white text then sits straight on the
          messages and pictures under it and can't be read. So the glass (and the field in it, whose text is the screen's)
          is made afresh once the box is shown, at full opacity. */}
      <GlassPill key={hidden ? "hidden" : "shown"} style={styles.composerBox}>
        {activeQuotes.length > 0 && (
          <View testID="composer-reply-bar" style={styles.quoteTray}>
            <ScrollView
              horizontal
              showsHorizontalScrollIndicator={false}
              keyboardShouldPersistTaps="handled"
              contentContainerStyle={[styles.quoteScroll, { gap: spacing.sm }]}
            >
              {activeQuotes.map((quote, index) => (
                <QuoteView
                  key={`${quote.id}-${index}`}
                  quote={quote}
                  variant="composer"
                  testID="composer-reply-chip"
                  onRemove={() => (onRemoveQuote ? onRemoveQuote(index) : onUnquote?.())}
                  removeLabel={activeQuotes.length > 1 ? `Remove quote ${index + 1}` : "Clear reply quote"}
                />
              ))}
              {activeQuotes.length > 1 && (
                <Pressable
                  onPress={() => (onClearQuotes ? onClearQuotes() : onUnquote?.())}
                  accessibilityRole="button"
                  accessibilityLabel="Clear all quotes"
                  testID="composer-clear-all-quotes"
                  hitSlop={6}
                  style={({ pressed }) => [
                    styles.clearAllPill,
                    { backgroundColor: colors.track, borderColor: colors.border },
                    pressed && styles.pressed,
                  ]}
                >
                  <Text variant="caption" tone="secondary" weight="600">
                    Clear
                  </Text>
                </Pressable>
              )}
            </ScrollView>
          </View>
        )}
        {voice.listening ? (
          <VoiceBar recorder={voice.recorder} onCancel={voice.discard} onDone={voice.toggle} />
        ) : (
          <View style={styles.field}>
            <IconButton
              icon="add"
              label={onQuickNote ? "Attach a picture or file, or write a quick note" : "Attach a picture or file"}
              onPress={() => setAttaching(true)}
              disabled={disabled}
            />
            {slotContext !== undefined || kernel !== undefined ? (
              <PluginSlot slot="composer_action" kernel={kernel} context={slotContext} inline bare />
            ) : null}
            <TextInput
              ref={assignInputRef}
              {...(mentionables && inputText.length > 0 ? { children: inlineMentionNodes } : { value: inputText })}
              onChangeText={handleChangeText}
              onSelectionChange={mentionables ? handleSelectionChange : undefined}
              onLayout={(e) => {
                const w = Math.floor(e.nativeEvent.layout.width);
                setInputWidth((prev) => (prev === w ? prev : w));
              }}
              placeholder={placeholder}
              placeholderTextColor={colors.textTertiary}
              multiline
              editable={!disabled}
              style={[
                styles.input,
                { color: colors.text },
                mentionables ? (inputDir === "rtl" ? styles.inputRtl : styles.inputLtr) : undefined,
              ]}
              accessibilityLabel={placeholder}
            />
            {dictation && !(showDualStopAndSend && inputText.trim() !== "") && (
              <Pressable
                onPress={voice.toggle}
                disabled={disabled || voice.preparing}
                accessibilityRole="button"
                accessibilityLabel={voice.preparing ? "Turning your words into text" : "Dictate"}
                hitSlop={inlineSlop}
                style={({ pressed }) => [styles.inline, pressed && styles.pressed]}
              >
                {voice.preparing ? (
                  <ActivityIndicator color={colors.textSecondary} />
                ) : (
                  <Icon name="mic-outline" size={20} color={colors.textSecondary} />
                )}
              </Pressable>
            )}
            {stopOnly && (
              <TurnButton label="Stop" icon="stop" tone="danger" onPress={() => turn.onStop()} a11y="Stop this turn" disabled={disabled} />
            )}
            {showDualStopAndSend && (
              <View style={styles.dualRow}>
                <Pressable
                  testID="composer-stop"
                  onPress={onStop}
                  disabled={disabled}
                  accessibilityRole="button"
                  accessibilityLabel={stopLabel}
                  hitSlop={goSlop}
                  style={({ pressed }) => [
                    styles.dualStop,
                    { backgroundColor: colors.surfaceRaised, borderColor: colors.border },
                    pressed && styles.pressed,
                  ]}
                >
                  <Icon name="stop" size={14} color={colors.text} weight="fill" />
                </Pressable>
                <SendButton
                  action={action}
                  onPress={() => send()}
                  onLongPress={handleOpenSendOptions}
                  stopLabel={stopLabel}
                  sendLabel={workingHint}
                  disabled={disabled}
                />
              </View>
            )}
            {!choosing && !stopOnly && !showDualStopAndSend && (
              <SendButton
                action={action}
                onPress={() => send()}
                onLongPress={handleOpenSendOptions}
                stopLabel={turn ? "Stop this turn" : stopLabel}
                sendLabel={workingHint}
                disabled={disabled}
              />
            )}
          </View>
        )}
      </GlassPill>
      {choosing && (
        <View style={[styles.row, { gap: spacing.sm }]}>
          <TurnButton label="Stop" icon="stop" tone="danger" onPress={() => turn.onStop()} a11y="Stop this turn" disabled={disabled} />
          <View style={styles.fill} />
          <TurnButton
            label="Queue"
            icon="time-outline"
            onPress={() => send("queue")}
            a11y="Queue it: runs after this turn"
            disabled={disabled}
          />
          <TurnButton
            label="Send now"
            icon="arrow-up"
            onPress={() => send("now")}
            a11y="Send now: stops this turn, then runs yours"
            disabled={disabled}
          />
        </View>
      )}
      <ActionSheet
        visible={attaching}
        actions={[
          { label: "Take photo", icon: "camera-outline", onPress: () => inBackground(uploads.takePhoto(), "Composer: takePhoto") },
          { label: "Record video", icon: "videocam-outline", onPress: () => inBackground(uploads.recordVideo(), "Composer: recordVideo") },
          ...(uploads.canScan
            ? [
                {
                  label: "Scan document",
                  icon: "scan-outline" as const,
                  onPress: () => inBackground(uploads.scanDocument(), "Composer: scanDocument"),
                },
              ]
            : []),
          {
            label: "Photo or video",
            icon: "images-outline",
            onPress: () => {
              if (onOpenGallery && RN.Platform?.OS === "ios") {
                onOpenGallery();
              } else {
                inBackground(uploads.pickMedia(), "Composer: pickMedia");
              }
            },
          },
          { label: "File", icon: "document-outline", onPress: () => inBackground(uploads.pickFile(), "Composer: pickFile") },
          ...(onQuickNote ? [{ label: "Quick note", icon: "create-outline" as const, onPress: onQuickNote }] : []),
        ]}
        onClose={() => setAttaching(false)}
      />
      <SendOptionsSheet
        visible={sendOptionsOpen}
        isBusy={working || turn !== null}
        onSelect={handleSelectSendOption}
        onClose={() => setSendOptionsOpen(false)}
      />
      {activePreviewId !== null && (
        <ComposerImageLightbox
          images={imageUploads}
          activeId={activePreviewId}
          onSelect={setPreviewUploadId}
          onClose={() => setPreviewUploadId(null)}
          onRemove={handleRemoveUpload}
        />
      )}
    </View>
  );
}

/** A running turn's choice under the box: Stop, Queue or Send now, outlined and equal, none filled as the default. */
function TurnButton({
  label,
  icon,
  onPress,
  a11y,
  tone,
  disabled,
}: {
  label: string;
  icon: IconName;
  onPress: () => void;
  a11y: string;
  tone?: "danger";
  disabled?: boolean;
}) {
  const { colors, spacing } = useTheme();
  const tint = tone === "danger" ? colors.danger : colors.text;
  return (
    <Pressable
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={a11y}
      hitSlop={6}
      style={({ pressed }) => [
        styles.turnButton,
        { gap: spacing.xs, borderColor: tone === "danger" ? colors.danger : colors.border, backgroundColor: colors.surface },
        pressed && styles.pressed,
      ]}
    >
      <Icon name={icon} size={14} color={tint} />
      <Text variant="footnote" weight="600" style={{ color: tint }}>
        {label}
      </Text>
    </Pressable>
  );
}

/** The "/" shortcuts that match what's typed, above the box; a tap writes one in. */
function Shortcuts({ items, onPick }: { items: readonly SlashShortcut[]; onPick: (s: SlashShortcut) => void }) {
  const { colors, radius, spacing } = useTheme();
  return (
    <View
      style={{
        borderRadius: radius.md,
        borderWidth: StyleSheet.hairlineWidth,
        borderColor: colors.border,
        backgroundColor: colors.surface,
        overflow: "hidden",
      }}
    >
      {items.map((s, i) => (
        <Pressable
          key={s.command}
          onPress={() => onPick(s)}
          accessibilityRole="button"
          accessibilityLabel={`${s.command}: ${s.label}`}
          style={({ pressed }) => [
            styles.row,
            { gap: spacing.md, paddingHorizontal: spacing.md, minHeight: 40 },
            i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.border },
            pressed && { backgroundColor: colors.surfaceRaised },
          ]}
        >
          <Text variant="callout" tone="accent" style={[styles.slash]}>
            {s.command}
          </Text>
          <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.fill}>
            {s.label}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

/** Why dictation, a picker or the camera failed, above the box; a tap hides it, or opens Settings when that's the fix. */
function ErrorLine({ text, onHide, settings }: { text: string; onHide: () => void; settings?: UploadError["settings"] }) {
  const { colors, radius, spacing } = useTheme();
  const open = () => {
    onHide();
    inBackground(Linking.openSettings(), "Composer: openSettings");
  };
  return (
    <Pressable
      onPress={settings ? open : onHide}
      accessibilityRole="button"
      accessibilityLabel={`${text} ${settings ? "Opens Settings." : "Tap to hide."}`}
      style={({ pressed }) => [errorBannerSurfaceStyle(colors, radius, spacing, StyleSheet.hairlineWidth), pressed && styles.pressed]}
    >
      <Text variant="footnote" tone="danger">
        {text}
        {settings && (
          <Text variant="footnote" tone="accent" weight="600">
            {" "}
            Open Settings
          </Text>
        )}
      </Text>
    </Pressable>
  );
}

function SendButton({
  action,
  onPress,
  onLongPress,
  stopLabel,
  sendLabel,
  disabled,
}: {
  action: ReturnType<typeof sendAction>;
  onPress: () => void;
  onLongPress?: () => void;
  stopLabel: string;
  sendLabel?: string;
  disabled: boolean;
}) {
  const { colors, warm } = useTheme();
  const stop = action === "stop";
  const send = action === "send" && !disabled;
  const off = disabled || action === "none" || action === "wait";
  const tone = sendButtonTone(send ? "send" : stop || action === "wait" ? "busy" : "rest", colors, warm);
  return (
    <Pressable
      testID="composer-send"
      onPress={onPress}
      onLongPress={send ? onLongPress : undefined}
      delayLongPress={320}
      disabled={off}
      accessibilityRole="button"
      accessibilityLabel={stop ? stopLabel : action === "wait" ? "Sending your files" : (sendLabel ?? "Send")}
      accessibilityState={{ disabled: off }}
      hitSlop={goSlop}
      style={({ pressed }) => [
        styles.send,
        { backgroundColor: pressed ? tone.pressedFill : tone.fill, borderColor: tone.edge },
        pressed && !send && styles.pressed,
      ]}
    >
      {action === "wait" ? (
        <ActivityIndicator color={tone.glyph} />
      ) : (
        <Icon name={stop ? "stop" : "arrow-up"} size={stop ? 16 : 20} color={tone.glyph} weight={stop ? "fill" : "bold"} />
      )}
    </Pressable>
  );
}

function IconButton({ icon, label, onPress, disabled }: { icon: IconName; label: string; onPress: () => void; disabled?: boolean }) {
  const { colors } = useTheme();
  return (
    <Pressable
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={label}
      style={({ pressed }) => [styles.inline, pressed && styles.pressed]}
      hitSlop={inlineSlop}
    >
      <Icon name={icon} size={21} color={disabled ? colors.textTertiary : colors.textSecondary} />
    </Pressable>
  );
}

// What's attached, small, above the box: tap an image to preview full screen, spinner while it goes up, a mark if it failed, × to take it off.
export function UploadStrip({
  uploads,
  onRemove,
  onPreviewImage,
}: {
  uploads: readonly Upload[];
  onRemove: (id: string) => void;
  onPreviewImage?: (id: string) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  return (
    <View style={[styles.uploadTray, uploadStripSurfaceStyle(colors, radius, spacing, StyleSheet.hairlineWidth)]}>
      <ScrollView
        horizontal
        keyboardShouldPersistTaps="handled"
        showsHorizontalScrollIndicator={false}
        contentContainerStyle={{ gap: spacing.sm }}
      >
        {uploads.map((u) => {
          const statusSuffix =
            u.status === "failed"
              ? `, ${u.error ?? "it didn't upload"}`
              : u.status === "sent"
                ? ""
                : `, ${u.status === "compressing" ? "shrinking" : "sending"} ${Math.round((u.progress ?? 0) * 100)}%`;
          const statusVeil =
            u.status !== "sent" ? (
              <View pointerEvents="none" style={[StyleSheet.absoluteFill, styles.center, styles.veil]}>
                {u.status === "failed" ? (
                  <Icon name="warning-outline" color={colors.warning} weight="duotone" />
                ) : u.status === "compressing" || (u.progress ?? 0) > 0 ? (
                  // How far it's come: a big video is made smaller first, then sent.
                  <Text variant="caption" weight="600" align="center" style={styles.onVeil}>
                    {u.status === "compressing" ? "Shrinking\n" : ""}
                    {Math.round((u.progress ?? 0) * 100)}%
                  </Text>
                ) : (
                  <ActivityIndicator color="#FFFFFF" />
                )}
              </View>
            ) : null;
          return (
            <View
              key={u.id}
              testID={`composer-upload-${u.id}`}
              style={[
                styles.thumb,
                {
                  borderRadius: radius.sm,
                  backgroundColor: colors.surface,
                  borderWidth: StyleSheet.hairlineWidth,
                  borderColor: colors.border,
                },
              ]}
            >
              {u.kind === "image" ? (
                <Pressable
                  testID={`composer-upload-preview-${u.id}`}
                  onPress={() => onPreviewImage?.(u.id)}
                  accessibilityRole="imagebutton"
                  accessibilityLabel={`Preview ${u.name}${statusSuffix}`}
                  accessibilityHint="Opens full-screen image preview"
                  style={({ pressed }) => [StyleSheet.absoluteFill, pressed && styles.pressed]}
                >
                  <Image source={{ uri: u.thumb ?? u.uri }} style={StyleSheet.absoluteFill} />
                  {statusVeil}
                </Pressable>
              ) : (
                <>
                  {u.thumb ? (
                    <Image source={{ uri: u.thumb }} style={StyleSheet.absoluteFill} />
                  ) : (
                    <View style={[styles.fill, styles.center, { padding: spacing.xs }]}>
                      <Icon name={u.kind === "video" ? "videocam-outline" : "document-outline"} size={20} color={colors.textSecondary} />
                      <Text variant="caption" numberOfLines={1} ellipsizeMode="middle">
                        {u.name}
                      </Text>
                    </View>
                  )}
                  {statusVeil}
                </>
              )}
              <Pressable
                testID={`composer-upload-remove-${u.id}`}
                onPress={() => onRemove(u.id)}
                accessibilityRole="button"
                accessibilityLabel={`Remove ${u.name}${statusSuffix}`}
                hitSlop={removeSlop}
                style={[styles.remove, { backgroundColor: colors.surface }]}
              >
                <Icon name="close" size={14} color={colors.text} />
              </Pressable>
            </View>
          );
        })}
      </ScrollView>
    </View>
  );
}

// The frames' measures: a 54-point capsule, 38-point inline buttons and a 40-point round button at its right. Each
// button's touch area reaches the app's minimum (minTap, 44 pt) through its hit slop, whatever it looks like.
const inlineSize = 38;
const inlineSlop = slopFor(inlineSize);
const goSize = 40;
const goSlop = slopFor(goSize);
const removeSize = 20;
const removeSlop = { top: 12, right: 12, bottom: 8, left: 8 };
const styles = StyleSheet.create({
  dock: { paddingHorizontal: 16, paddingTop: 6, paddingBottom: 6 },
  // A capsule while it holds one line; its corners stay round (27) as it grows.
  composerBox: { flexDirection: "column", borderRadius: 27 },
  quoteTray: { paddingTop: 10, paddingBottom: 2 },
  quoteScroll: { paddingHorizontal: 10, alignItems: "flex-start" },
  clearAllPill: {
    alignSelf: "flex-start",
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 10,
    paddingVertical: 5,
  },
  uploadTray: { overflow: "hidden" },
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  center: { alignItems: "center", justifyContent: "center" },
  // 40 + 2×7: the 54pt single-row capsule, 8 before the + and 7 after the round button.
  field: { flexDirection: "row", alignItems: "flex-end", minHeight: 54, paddingLeft: 8, paddingRight: 7, paddingVertical: 7 },
  input: { flex: 1, maxHeight: 140, minHeight: 40, fontSize: 16.5, lineHeight: 21, paddingTop: 9, paddingBottom: 9, paddingHorizontal: 4 },
  inputLtr: { writingDirection: "ltr", textAlign: "left" },
  inputRtl: { writingDirection: "rtl", textAlign: "right" },
  inline: { width: inlineSize, height: inlineSize, marginBottom: 1, alignItems: "center", justifyContent: "center" },
  dualRow: { flexDirection: "row", alignItems: "center", gap: 6 },
  dualStop: {
    width: goSize,
    height: goSize,
    borderRadius: goSize / 2,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  send: {
    width: goSize,
    height: goSize,
    marginLeft: 3,
    borderRadius: goSize / 2,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: { opacity: 0.6 },
  turnButton: { flexDirection: "row", alignItems: "center", height: 34, paddingHorizontal: 14, borderRadius: 17, borderWidth: 1 },
  hintRow: { flexDirection: "row", justifyContent: "flex-end", paddingHorizontal: 4 },
  hintPill: { borderRadius: 999, borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 8, paddingVertical: 2 },
  slash: { width: 92, fontFamily: monoFont },
  thumb: { width: 64, height: 64, overflow: "hidden" },
  veil: { backgroundColor: "rgba(0,0,0,0.35)" },
  onVeil: { color: "#FFFFFF" },
  remove: {
    position: "absolute",
    top: 3,
    right: 3,
    width: removeSize,
    height: removeSize,
    borderRadius: removeSize / 2,
    alignItems: "center",
    justifyContent: "center",
  },
});
