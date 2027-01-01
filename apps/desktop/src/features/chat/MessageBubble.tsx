import { formatFoldedWorkSummary } from "@opensecond/client-sync/chatMotions";
import type { MemoryAttributionItem } from "@opensecond/client-sync/mentionsAndActions";
import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import type { AnchorThread, ChatFile, ChatMsg, IncidentReportBlock, MessageRef } from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import {
  Badge,
  CastTile,
  ContextMenu,
  DropdownMenu,
  IconButton,
  Markdown,
  cn,
  mentionTagColor,
  useTheme,
  useToast,
  type MenuEntry,
  type TeammateRole,
  Icon,
} from "@/design-system/index.ts";
import { normalizeMentionKey } from "./mentionTags.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { roomAgent } from "@/features/shell/sidebarRooms.ts";
import { resolveMessageAuthor } from "./messageAuthor.ts";
import { useMentionProfiles } from "./useComposerMentions.tsx";
import type { ReplyTarget } from "@/state/workspaceStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CHAT_PROSE, recapLabel } from "./agent/agentSurfaces.ts";
import { RecapLine, WorkedRecap } from "./agent/ThreadMarks.tsx";
import { MessageAttachments } from "./MessageAttachments.tsx";
import { ProposalCards } from "./ProposalCards.tsx";
import { QuickReplies } from "./QuickReplies.tsx";
import { EventBatch } from "./EventBatch.tsx";
import { GroupEventPill } from "./GroupEventPill.tsx";
import { getGroupEventBlock } from "./groupInfoModel.ts";
import { isRollup } from "./eventRows.ts";
import { isThreadUpdate } from "./threadUpdateDetect.ts";
import { openRoomSidebarAgentInfo } from "./sidebar/roomSidebarStore.ts";
import { buildExtraMessageMenuEntries, formatForPasting } from "./messageExtraActions.ts";
import { QuoteCard } from "./QuoteCard.tsx";
import { ThreadChip } from "./ThreadChip.tsx";
import { openOpensecondHref, openThreadInPane } from "./sidebar/openThread.ts";
import { canQuoteMessage, readDomMessageSelection } from "./quoteSelection.ts";
import { messageQuotesOf } from "./quoteTargets.ts";
import { buildOpsMenuDescriptor, getOpsReportReceiptBlock, hasIncidentReportBlock } from "./opsBlocks.ts";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";
import { IssueEmblem } from "@/features/issues/IssueIcons.tsx";
import { linkedIssueIdOf } from "@/features/issues/issuesChannel.ts";
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import {
  safeContributionCall,
  safeContributionMatch,
  useMessageDecorators,
  type DesktopMessageDecoratorContext,
} from "@/plugins/contributionSockets.tsx";

const LazyMessageBlocks = lazy(() => import("./MessageBlocks.tsx").then((m) => ({ default: m.MessageBlocks })));
const LazyOpsReportReceiptPill = lazy(() => import("./OpsReportReceiptPill.tsx").then((m) => ({ default: m.OpsReportReceiptPill })));
const LazyThreadUpdateRow = lazy(() => import("./ThreadUpdateRow.tsx").then((m) => ({ default: m.ThreadUpdateRow })));

export function isHtmlReportTarget(href: string): boolean {
  const clean = href.split("?")[0]?.split("#")[0]?.toLowerCase() ?? "";
  return clean.endsWith(".html") || clean.endsWith(".htm") || href.startsWith("preview://");
}

export interface MessageBubbleProps {
  message: ChatMsg;
  authorLabel: string;
  isPinned: boolean;
  isHighlighted: boolean;
  onReply: (target: ReplyTarget) => void;
  onJumpToMessage: (messageId: number) => void;
  onPinToggle: (messageId: number, currentlyPinned: boolean) => Promise<void>;
  onOpenReport: (title: string, url: string) => void;
  onOpenTrace: (messageId: number) => void;
  onBranchAsTask?: (message: ChatMsg) => void;
  onExplainSimply?: (prompt: string) => void;
  onNavigate: (route: DesktopRoute) => void;
  onOpenExternal: (url: string) => void;
  /** Opens an inline thread anchor inside the channel's right sidebar. */
  onOpenThread?: (thread: AnchorThread) => void;
  /** How long the agent worked on this reply (for the "Worked for" recap), when known. */
  workedMs?: number | null;
  /** The room it is in: its proposals are started and set aside there. */
  roomId?: number;
  /** Set only on the room's latest message: sends one of its one-tap answers. */
  onQuickReply?: (text: string) => void;
  /** Names `@name` shows as a mention chip. */
  mentions?: readonly string[];
  /** `replying to @<person>`: an Agent's answer to a message that mentioned it. */
  replyingTo?: string | null;
  /** Which of the cast wrote it (the Lead when left out), and the role written after its name ("Lead"). */
  authorRole?: TeammateRole;
  authorTitle?: string | null;
  /** True in a private 1:1 Agent DM to keep turn headers quiet without repeating role badges. */
  isDirectDm?: boolean;
  /** False when a newer ask rollup for the same thread supersedes this one in a parent timeline. */
  isLatestAskForThread?: boolean;
  /** True right after this reply hands off so the character settles with happy `^ ^` eyes. */
  justArrived?: boolean;
  /** Whether the active room supports reporting messages to `#ops`. */
  canReport?: boolean;
  /** Device-local offline/review/failed Ops report entry for this message. */
  localOpsReport?: DesktopOpsOutboxEntry | null;
  /** True when the server is unreachable (distinct from no internet). */
  serverUnreachable?: boolean;
  /** Opens the lazy Report to Ops confirmation sheet for this message. */
  onReportToOps?: (message: ChatMsg, opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null }) => void;
  /** Retries a failed device-local Ops report. */
  onRetryOpsReport?: (messageId: number) => void;
  /** Opens the Report to Ops dialog from a resolved incident card. */
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  /** Tracks this message as an issue in `# issues` (or opens its linked issue). */
  onTrackAsIssue?: (message: ChatMsg) => void;
  /** Recalls an unreplied user message back into the composer for editing. */
  onPullBack?: (message: ChatMsg) => void;
}

/** A chat turn: the assistant's 14/22 prose under a quiet mark · name · time header (with its "Worked for" recap inline), an r18 bubble for the user. */
export function MessageBubble({
  message,
  authorLabel,
  isPinned,
  isHighlighted,
  onReply,
  onJumpToMessage,
  onPinToggle,
  onOpenReport,
  onOpenTrace,
  onBranchAsTask,
  onExplainSimply,
  onNavigate,
  onOpenExternal,
  onOpenThread,
  workedMs,
  roomId,
  onQuickReply,
  mentions,
  replyingTo,
  authorRole = "lead",
  authorTitle,
  isDirectDm = false,
  isLatestAskForThread,
  justArrived = false,
  canReport = false,
  localOpsReport = null,
  serverUnreachable = false,
  onReportToOps,
  onRetryOpsReport,
  onReportAgainFromCard,
  onTrackAsIssue,
  onPullBack,
}: MessageBubbleProps) {
  const store = useWorkspaceStoreApi();
  const issues = useWorkspace((s) => s.state?.issues);
  const { pushToast } = useToast();
  const [copied, setCopied] = useState(false);
  const [showRecall, setShowRecall] = useState(false);
  const [happy, setHappy] = useState(Boolean(justArrived));
  useEffect(() => {
    if (!justArrived) {
      setHappy(false);
      return undefined;
    }
    setHappy(true);
    const timer = setTimeout(() => setHappy(false), 1200);
    return () => clearTimeout(timer);
  }, [justArrived]);
  const resolveTaskTitle = useCallback((taskId: number) => issues?.find((issue) => issue.id === taskId)?.title, [issues]);
  const { scheme } = useTheme();
  const rooms = useWorkspace((s) => s.state?.rooms);
  const agents = useWorkspace((s) => s.state?.agents);
  const mentionProfiles = useMentionProfiles(roomId);
  const renderMention = useCallback(
    (name: string, _raw: string, key: string) => {
      const normalized = normalizeMentionKey(name);
      const profile = mentionProfiles.get(normalized);
      const displayName = profile?.name ?? name.replace(/[ \u00A0-]+/g, " ");
      const role = profile?.role ?? castRoleFor({ id: displayName, name: displayName });
      const canOpenInfo = profile?.kind === "agent" && roomId != null;
      const focusKey = roomId != null ? `${roomId}:${message.id}:${key}` : undefined;
      const openInfo = (el: HTMLElement | null) => {
        if (canOpenInfo) openRoomSidebarAgentInfo(roomId, profile.id, el, focusKey);
      };
      return (
        <bdi
          key={key}
          data-testid="mention-tag"
          data-mention-focus-key={focusKey}
          data-role={role}
          role={canOpenInfo ? "button" : undefined}
          tabIndex={canOpenInfo ? 0 : undefined}
          aria-label={canOpenInfo ? `${displayName}. Opens agent info` : `@${displayName}`}
          style={{ color: mentionTagColor(role, scheme) }}
          onClick={
            canOpenInfo
              ? (e) => {
                  e.stopPropagation();
                  openInfo(e.currentTarget);
                }
              : undefined
          }
          onKeyDown={
            canOpenInfo
              ? (e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    e.stopPropagation();
                    openInfo(e.currentTarget);
                  }
                }
              : undefined
          }
          className={cn(
            "rounded-[4px] transition-opacity duration-[90ms] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-text)]",
            canOpenInfo && "cursor-pointer hover:underline hover:underline-offset-[3px] hover:decoration-1 active:opacity-60",
            displayName.length < 25 && "whitespace-nowrap",
          )}
        >
          @{displayName}
        </bdi>
      );
    },
    [mentionProfiles, message.id, roomId, scheme],
  );
  // A thread is drawn as whoever works it: the teammate whose room it runs in, else the one writing.
  const threadRole = (t: AnchorThread): TeammateRole => {
    const agent = roomAgent(t.room, rooms ?? [], agents);
    return agent ? castRoleFor(agent) : authorRole;
  };

  const messageDecorators = useMessageDecorators();
  const { decoratedEventRow, decoratedFooterNode } = useMemo(() => {
    if (messageDecorators.length === 0) return { decoratedEventRow: null, decoratedFooterNode: null };
    const ctx: DesktopMessageDecoratorContext = { message, roomId, isPinned, isHighlighted, authorLabel, isDirectDm };
    const matched = messageDecorators.filter((e) => safeContributionMatch(e.value, ctx));
    if (matched.length === 0) return { decoratedEventRow: null, decoratedFooterNode: null };
    for (const entry of matched) {
      if (!entry.value.renderRow) continue;
      const node = safeContributionCall(() => entry.value.renderRow!(ctx));
      if (node !== null && node !== false) return { decoratedEventRow: { entry, node }, decoratedFooterNode: null };
    }
    const items: React.ReactNode[] = [];
    for (const entry of matched) {
      if (!entry.value.renderFooter) continue;
      const node = safeContributionCall(() => entry.value.renderFooter!(ctx));
      if (node !== null && node !== false) {
        items.push(
          <PluginErrorBoundary
            key={`${entry.pluginId}:${entry.id}`}
            pluginId={entry.pluginId}
            pluginName={entry.pluginId}
            slotId={`message-footer:${entry.id}`}
          >
            {node}
          </PluginErrorBoundary>,
        );
      }
    }
    const footer =
      items.length > 0 ? (
        <div
          data-testid={`message-decorator-footer-${message.id}`}
          className={cn("flex flex-col gap-1 pt-0.5", message.mine && "items-end")}
        >
          {items}
        </div>
      ) : null;
    return { decoratedEventRow: null, decoratedFooterNode: footer };
  }, [authorLabel, isDirectDm, isHighlighted, isPinned, message, messageDecorators, roomId]);

  if (decoratedEventRow) {
    return (
      <div
        data-message-id={message.id}
        data-testid={`message-decorator-row-${message.id}`}
        className={cn(
          "flex w-full items-center justify-center rounded-[var(--eh-radius-md)]",
          isHighlighted && "bg-[var(--eh-selected-bg)] px-2 ring-2 ring-[var(--eh-text)]",
        )}
      >
        <PluginErrorBoundary
          pluginId={decoratedEventRow.entry.pluginId}
          pluginName={decoratedEventRow.entry.pluginId}
          slotId={`message-row:${decoratedEventRow.entry.id}`}
        >
          {decoratedEventRow.node}
        </PluginErrorBoundary>
      </div>
    );
  }

  const groupBlock = getGroupEventBlock(message);
  if (groupBlock) {
    return <GroupEventPill block={groupBlock} fallbackText={message.text} id={message.id} isHighlighted={isHighlighted} />;
  }

  if (message.event && !isRollup(message)) {
    return <EventBatch text={message.text} noticer={authorLabel} ids={[message.id]} isHighlighted={isHighlighted} />;
  }

  if (isThreadUpdate(message)) {
    return (
      <Suspense fallback={null}>
        <LazyThreadUpdateRow
          message={message}
          roomId={roomId}
          isDirectDm={isDirectDm}
          isHighlighted={isHighlighted}
          isLatestAskForThread={isLatestAskForThread}
          onOpenThread={onOpenThread}
          onOpenReport={onOpenReport}
          onOpenExternal={onOpenExternal}
          onOpenLink={(href) => {
            if (isHtmlReportTarget(href)) {
              const label = href.split("/").pop()?.split("?")[0] ?? "HTML Report";
              onOpenReport(label, href);
              return;
            }
            if (href.startsWith("opensecond://")) {
              openOpensecondHref(store, href, roomId, onNavigate);
              return;
            }
            onOpenExternal(href);
          }}
          resolveTaskTitle={resolveTaskTitle}
        />
      </Suspense>
    );
  }

  const handleLink = (href: string) => {
    if (isHtmlReportTarget(href)) {
      const label = href.split("/").pop()?.split("?")[0] ?? "HTML Report";
      onOpenReport(label, href);
      return;
    }
    if (href.startsWith("opensecond://")) {
      openOpensecondHref(store, href, roomId, onNavigate);
      return;
    }
    onOpenExternal(href);
  };

  const handleRefClick = (ref: MessageRef) => {
    if ((ref.kind === "report" || (ref.url && isHtmlReportTarget(ref.url))) && ref.url) {
      onOpenReport(ref.title ?? ref.label, ref.url);
      return;
    }
    if (ref.kind === "task" && typeof ref.task === "number") {
      openThreadInPane(store, { kind: "task", taskId: ref.task, roomId });
      return;
    }
    if (ref.kind === "thread") {
      if (typeof ref.task === "number") {
        openThreadInPane(store, { kind: "task", taskId: ref.task, roomId });
        return;
      }
      if (typeof ref.room === "number") {
        openThreadInPane(store, { kind: "threadRoom", threadRoomId: ref.room, hostRoomId: roomId ?? 1 });
        return;
      }
    }
    if (ref.url) {
      onOpenExternal(ref.url);
    }
  };

  const handleFileClick = (file: ChatFile) => {
    if (isHtmlReportTarget(file.url) || file.name.toLowerCase().endsWith(".html")) {
      onOpenReport(file.name, file.url);
      return;
    }
    store.getState().openFileViewer(file, "modal");
  };

  const copyFullText = () => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(formatForPasting(message.text)).catch(() => undefined);
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const replyWhole = () => {
    onReply({
      messageId: message.id,
      mine: message.mine,
      at: message.at,
      previewText: message.text.replace(/\s+/g, " ").trim().slice(0, 160),
      quotedExcerpt: null,
    });
  };

  const buildMenuItems = (): MenuEntry[] => {
    const entries: MenuEntry[] = [];
    const activeSelection = canQuoteMessage(message) ? readDomMessageSelection() : null;
    if (activeSelection && activeSelection.messageId === message.id) {
      entries.push({
        id: "quote-selection",
        label: "Quote selection",
        icon: <Icon name="quote" className="h-3.5 w-3.5" />,
        shortcut: "⌘⇧Q",
        onSelect: () => {
          onReply({
            messageId: message.id,
            mine: message.mine,
            at: message.at,
            previewText: activeSelection.excerpt,
            quotedExcerpt: activeSelection.excerpt,
          });
          window.getSelection()?.removeAllRanges();
        },
      });
    }
    entries.push(
      {
        id: "reply",
        label: "Reply",
        icon: <Icon name="reply" className="h-3.5 w-3.5" />,
        onSelect: replyWhole,
      },
      {
        id: "pin",
        label: isPinned ? "Unpin message" : "Pin message",
        icon: isPinned ? <Icon name="pin-off" className="h-3.5 w-3.5" /> : <Icon name="pin" className="h-3.5 w-3.5" />,
        onSelect: () => {
          onPinToggle(message.id, isPinned).catch((err) => {
            pushToast({
              title: isPinned ? "Failed to unpin message" : "Failed to pin message",
              description: err instanceof Error ? err.message : "Request failed",
              tone: "danger",
            });
          });
        },
      },
      {
        id: "copy",
        label: "Copy message text",
        icon: <Icon name="copy" className="h-3.5 w-3.5" />,
        onSelect: copyFullText,
      },
    );
    if (message.trace) {
      entries.push({
        id: "trace",
        label: "Inspect turn trace",
        icon: <Icon name="activity" className="h-3.5 w-3.5" />,
        onSelect: () => onOpenTrace(message.id),
      });
    }
    const extraEntries = buildExtraMessageMenuEntries({
      message,
      onCopyLink: (url) => {
        if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
          navigator.clipboard.writeText(url).catch(() => undefined);
        }
        pushToast({ title: "Link copied", tone: "info" });
      },
      onExplainSimply,
      onBranchAsTask,
    });
    entries.push(...extraEntries);
    const hasTrailingSep = extraEntries.some((entry) => entry.kind === "separator");
    if ((canTrackIssue || canReportMessage) && !hasTrailingSep) {
      entries.push({ kind: "separator", id: "issue-ops-sep" });
    }
    if (canTrackIssue) {
      entries.push({
        id: "track-issue",
        label: linkedIssueId != null ? `Open T-${linkedIssueId}` : "Track as issue",
        subtitle: linkedIssueId != null ? "Tracked for your team" : "Something for your team to do",
        icon: <IssueEmblem size={14} />,
        onSelect: () => onTrackAsIssue?.(message),
      });
    }
    if (canReportMessage) {
      const desc = buildOpsMenuDescriptor(opsReceipt, localOpsReport);
      entries.push({
        id: "report-ops",
        label: desc.label,
        subtitle: desc.subtitle,
        disabled: desc.disabled,
        icon: <Icon name="bug" className="h-3.5 w-3.5" />,
        onSelect: () => {
          if ((desc.kind === "open" || desc.kind === "investigating") && opsReceipt) {
            store
              .getState()
              .jumpToMessage(opsReceipt.targetRoomId, opsReceipt.reportMessageId)
              .then((found) => {
                if (!found) pushToast({ title: "The message was deleted", tone: "info" });
              })
              .catch(() => undefined);
          } else if (desc.kind === "report_again" && opsReceipt) {
            onReportToOps?.(message, { previousReportId: opsReceipt.reportId });
          } else {
            onReportToOps?.(message, { localEntry: localOpsReport });
          }
        },
      });
    }
    return entries;
  };

  const quoteItems = messageQuotesOf(message);
  // Quotes that carry comments stack full width, each comment under its own excerpt.
  const commented = quoteItems.some((quote) => quote.comment);
  const sharedQuoteBlock = quoteItems.length > 0 && (
    <div
      data-testid={`reply-quotes-${message.id}`}
      className={cn(
        "flex max-w-full min-w-0 gap-2",
        commented ? "flex-col" : "flex-nowrap items-stretch overflow-x-auto pb-0.5 [scrollbar-width:thin]",
      )}
    >
      {quoteItems.map((quote, index) => (
        <QuoteCard
          key={`${quote.id}-${index}`}
          text={quote.text}
          surface={message.mine ? "user-bubble" : "assistant"}
          comment={quote.comment}
          wide={commented}
          testId={index === 0 ? `reply-quote-${message.id}` : `reply-quote-${message.id}-${index}`}
          ariaLabel={`Jump to replied message: ${quote.text.slice(0, 80)}`}
          onClick={() => onJumpToMessage(quote.id)}
        />
      ))}
    </div>
  );

  const isUploadingImages = message.id < 0 && Boolean(message.files?.some((f) => f.kind === "image"));
  const sharedAttachments = (
    <MessageAttachments
      files={message.files}
      mine={message.mine}
      uploading={isUploadingImages}
      onOpenFile={handleFileClick}
      onOpenExternal={onOpenExternal}
    />
  );

  const sharedRefs = message.refs && message.refs.length > 0 && (
    <div className="flex flex-wrap gap-1.5 pt-0.5">
      {message.refs.map((ref, idx) => (
        <button
          key={`${ref.label}-${idx}`}
          type="button"
          onClick={() => handleRefClick(ref)}
          className="inline-flex items-center gap-1.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/70 px-2.5 py-1 text-caption font-medium text-[var(--eh-text)] transition-colors duration-150 hover:border-[var(--eh-border)] hover:bg-[var(--eh-hover)]"
        >
          <Icon name="file-code" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{ref.title ?? ref.label}</span>
          <Icon name="arrow-up-right" className="h-3 w-3 shrink-0 opacity-75" />
        </button>
      ))}
    </div>
  );

  const sharedThreads = message.threads && message.threads.length > 0 && (
    <div className="mt-[3px] flex flex-wrap items-start gap-2">
      {message.threads.map((t) => (
        <ThreadChip
          key={`${t.task}-${t.room}`}
          thread={t}
          role={threadRole(t)}
          onOpen={() => {
            if (onOpenThread) {
              onOpenThread(t);
              return;
            }
            if (t.task > 0) openThreadInPane(store, { kind: "task", taskId: t.task, roomId });
            else openThreadInPane(store, { kind: "threadRoom", threadRoomId: t.room, hostRoomId: roomId ?? 1 });
          }}
        />
      ))}
    </div>
  );

  const statusBadges = isPinned && (
    <div className="flex flex-wrap items-center gap-1.5">
      <Badge tone="accent" variant="soft" data-testid={`pinned-badge-${message.id}`}>
        <Icon name="pin" weight="fill" className="mr-1 h-2.5 w-2.5" />
        Pinned
      </Badge>
    </div>
  );

  const isIncidentCard = hasIncidentReportBlock(message.blocks);
  const opsReceipt = getOpsReportReceiptBlock(message.blocks);
  const linkedIssueId = linkedIssueIdOf(message);
  const canTrackIssue = Boolean(onTrackAsIssue && !message.event && message.id > 0 && !isIncidentCard);
  const canReportMessage = Boolean(canReport && onReportToOps && !message.event && message.id > 0 && !isIncidentCard);
  const opsReceiptPill =
    localOpsReport || opsReceipt ? (
      <Suspense fallback={null}>
        <LazyOpsReportReceiptPill
          receipt={opsReceipt}
          localEntry={localOpsReport}
          serverUnreachable={serverUnreachable}
          align={message.mine ? "end" : "start"}
          onOpenReview={() => onReportToOps?.(message, { localEntry: localOpsReport })}
          onRetryLocal={() => onRetryOpsReport?.(message.id)}
        />
      </Suspense>
    ) : null;

  // Quiet actions (time, copy, quote, track as issue, more menu): persisted turns only, revealed on hover or focus.
  // Pin, branch, Track as issue, and Report to Ops live in the menu.
  const quietActions = (
    <div
      data-testid={`message-footer-${message.id}`}
      className="absolute top-full z-10 flex h-7 items-center gap-0.5 opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100"
    >
      <span className="mr-1.5 text-micro text-[var(--eh-text-faint)] tabular-nums">{message.time}</span>
      <IconButton
        size="sm"
        variant="ghost"
        aria-label="Copy message"
        tooltip={copied ? "Copied" : "Copy"}
        icon={copied ? <Icon name="check" className="h-4 w-4 text-[var(--eh-success)]" /> : <Icon name="copy" className="h-4 w-4" />}
        onClick={copyFullText}
      />
      <IconButton
        size="sm"
        variant="ghost"
        aria-label="Quote in reply"
        tooltip="Quote"
        icon={<Icon name="quote" className="h-4 w-4" />}
        onClick={replyWhole}
      />
      {canTrackIssue && (
        <IconButton
          size="sm"
          variant="ghost"
          data-testid={`track-issue-btn-${message.id}`}
          aria-label={linkedIssueId != null ? `Open T-${linkedIssueId}` : "Track as issue"}
          tooltip={linkedIssueId != null ? `Open T-${linkedIssueId}` : "Track as issue"}
          icon={<IssueEmblem size={16} />}
          onClick={() => onTrackAsIssue?.(message)}
        />
      )}
      {message.mine && !message.event && message.id > 0 && onPullBack && (
        <button
          type="button"
          data-testid="pull-back-message-btn"
          aria-label="Pull back message"
          onClick={() => onPullBack(message)}
          className="inline-flex h-6 items-center gap-1 rounded-[var(--eh-radius-sm)] px-2 text-micro font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="undo" className="h-3 w-3" aria-hidden="true" />
          <span>Pull back</span>
        </button>
      )}
      <PluginSlot slot="chat_message_action" inline context={{ message, roomId, isPinned }} />
      <DropdownMenu
        align={message.mine ? "end" : "start"}
        items={buildMenuItems()}
        aria-label="Message actions"
        trigger={({ toggle, "aria-expanded": expanded, "aria-haspopup": haspopup }) => (
          <IconButton
            size="sm"
            variant="ghost"
            data-testid={`message-more-btn-${message.id}`}
            aria-label="More actions"
            tooltip="More"
            aria-expanded={expanded}
            aria-haspopup={haspopup}
            icon={<Icon name="more-horizontal" className="h-4 w-4" />}
            onClick={toggle}
          />
        )}
      />
    </div>
  );

  if (message.mine) {
    return (
      <ContextMenu items={buildMenuItems} aria-label="Message actions">
        <div
          data-message-id={message.id}
          data-chat-role="user"
          data-testid={`chat-message-${message.id}`}
          className={cn(
            "group relative flex flex-col items-end gap-1 rounded-[var(--eh-radius-md)] transition-all duration-200 [&>[data-testid^=message-footer]]:right-0",
            isHighlighted && "bg-[var(--eh-selected-bg)] px-2 ring-2 ring-[var(--eh-text)]",
          )}
        >
          {isIncidentCard && message.blocks?.length ? (
            <div className="flex w-full max-w-[600px] min-w-0 flex-col gap-2">
              <Suspense fallback={null}>
                <LazyMessageBlocks
                  blocks={message.blocks}
                  roomId={roomId ?? 1}
                  messageId={message.id}
                  messageText={message.text}
                  onReportAgain={onReportAgainFromCard}
                  onNavigate={onNavigate}
                  onOpenExternal={onOpenExternal}
                />
              </Suspense>
              {sharedAttachments}
              {sharedRefs}
              {sharedThreads}
            </div>
          ) : (
            <div
              data-testid={`user-bubble-${message.id}`}
              className="flex max-w-[500px] min-w-0 flex-col gap-2 rounded-[18px] bg-[var(--eh-bubble-mine)] px-4 py-[11px] text-[var(--eh-text)]"
            >
              {sharedQuoteBlock}
              {message.text && (
                <Markdown
                  source={message.text}
                  onOpenLink={handleLink}
                  taskRefs
                  resolveTaskTitle={resolveTaskTitle}
                  mentions={mentions}
                  renderMention={renderMention}
                  onUserBubble
                  className={CHAT_PROSE}
                />
              )}
              {sharedAttachments}
              {sharedRefs}
              {sharedThreads}
            </div>
          )}
          {opsReceiptPill}
          {decoratedFooterNode}
          {statusBadges}

          {quietActions}
        </div>
      </ContextMenu>
    );
  }

  const currentRoom = roomId != null ? rooms?.find((r) => r.id === roomId) : undefined;
  const resolvedAuthor = resolveMessageAuthor({
    message,
    agents,
    room: currentRoom,
    fallbackLabel: authorLabel,
    fallbackRole: authorRole,
    fallbackTitle: authorTitle ?? null,
    isDirectDm,
  });
  // Every assistant turn starts on a quiet landmark: its name, its role and the time (its face sits beside the turn).
  const turnMeta = [resolvedAuthor.title, message.time].filter(Boolean).join(" · ");
  const turnHead = (
    <div
      data-testid={`assistant-turn-head-${message.id}`}
      data-multi-agent-attribution={resolvedAuthor.isMultiAgent ? "true" : undefined}
      data-dm-quiet={isDirectDm && !resolvedAuthor.isMultiAgent ? "true" : undefined}
      className="flex min-w-0 items-baseline gap-2"
    >
      <span className="text-chat leading-[1.4] font-semibold tracking-[-0.01em] text-[var(--eh-text)]">{resolvedAuthor.label}</span>
      {turnMeta && <span className="text-list tabular-nums text-[var(--eh-text-faint)]">{turnMeta}</span>}
    </div>
  );

  return (
    <ContextMenu items={buildMenuItems} aria-label="Message actions">
      <div
        data-message-id={message.id}
        data-chat-role="assistant"
        data-author-agent-id={resolvedAuthor.agentId ?? undefined}
        data-testid={`chat-message-${message.id}`}
        className={cn(
          "group flex w-full items-start gap-[13px] rounded-[var(--eh-radius-md)] transition-all duration-200",
          isHighlighted && "bg-[var(--eh-selected-bg)] px-2.5 ring-2 ring-[var(--eh-text)]",
        )}
      >
        <CastTile
          role={resolvedAuthor.role}
          state={happy ? "happy" : "idle"}
          size={34}
          radius={10}
          data-testid={`assistant-turn-face-${message.id}`}
        />
        <div className="relative flex min-w-0 flex-1 flex-col items-start gap-0.5">
          {message.trace ? (
            <>
              <WorkedRecap lead={turnHead} label={recapLabel(workedMs ?? null, message.trace.steps)}>
                <RecapLine icon="list-checks">
                  {message.trace.steps} {message.trace.steps === 1 ? "step" : "steps"}
                </RecapLine>
                {message.trace.files > 0 && (
                  <RecapLine icon="file-text">
                    Touched {message.trace.files} {message.trace.files === 1 ? "file" : "files"} (+{message.trace.added} −
                    {message.trace.removed})
                  </RecapLine>
                )}
                {message.trace.commands > 0 && (
                  <RecapLine icon="terminal">
                    Ran {message.trace.commands} {message.trace.commands === 1 ? "command" : "commands"}
                  </RecapLine>
                )}
                <button
                  type="button"
                  data-testid={`message-trace-${message.id}`}
                  onClick={() => onOpenTrace(message.id)}
                  className="inline-flex items-center gap-2 self-start text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
                >
                  <Icon name="activity" className="h-3.5 w-3.5" />
                  Inspect the trace
                </button>
              </WorkedRecap>
              {(() => {
                const folded = formatFoldedWorkSummary({
                  durationMs: workedMs ?? null,
                  ...message.trace,
                });
                return folded ? (
                  <button
                    type="button"
                    data-testid="folded-work-summary"
                    onClick={() => onOpenTrace(message.id)}
                    className="rounded-full border border-[var(--eh-border-subtle)] px-2 py-0.5 text-caption text-[var(--eh-text-muted)] tabular-nums hover:text-[var(--eh-text)]"
                  >
                    {folded}
                  </button>
                ) : null;
              })()}
            </>
          ) : (
            turnHead
          )}

          {statusBadges}

          {replyingTo && (
            <span data-testid="replying-to" className="inline-flex items-center gap-1 text-caption text-[var(--eh-text-faint)]">
              <Icon name="reply" className="h-3 w-3" aria-hidden="true" />
              {replyingTo}
            </span>
          )}

          <div className="flex w-full min-w-0 flex-col gap-2 text-[var(--eh-text)]">
            {sharedQuoteBlock}
            <Markdown
              source={message.text}
              onOpenLink={handleLink}
              taskRefs
              resolveTaskTitle={resolveTaskTitle}
              mentions={mentions}
              renderMention={renderMention}
              className={CHAT_PROSE}
            />
            {sharedAttachments}
            {sharedRefs}
            {sharedThreads}
            {roomId !== undefined && message.proposals?.length ? (
              <ProposalCards message={message} roomId={roomId} onNavigate={onNavigate} />
            ) : null}
            {message.blocks?.length ? (
              <Suspense fallback={null}>
                <LazyMessageBlocks
                  blocks={message.blocks}
                  roomId={roomId ?? 1}
                  messageId={message.id}
                  messageText={message.text}
                  onReportAgain={onReportAgainFromCard}
                  onNavigate={onNavigate}
                  onOpenExternal={onOpenExternal}
                />
              </Suspense>
            ) : null}
            {(() => {
              const raw = (message as { recalledFrom?: MemoryAttributionItem[] }).recalledFrom;
              const items = Array.isArray(raw) ? raw.filter((i) => i && typeof i.label === "string" && i.label.trim()) : [];
              if (items.length === 0) return null;
              const first = items[0]!;
              const text = items.length === 1 ? `Remembered from ${first.label}` : `Remembered from ${first.label} +${items.length - 1}`;
              const snippet = items.find((i) => i.snippet?.trim())?.snippet?.trim();
              return (
                <div className="flex flex-col gap-1 pt-0.5">
                  <button
                    type="button"
                    data-testid="memory-attribution-line"
                    onClick={() =>
                      first.roomId && first.roomId > 0 ? onNavigate({ kind: "room", roomId: first.roomId }) : setShowRecall((v) => !v)
                    }
                    className="inline-flex w-fit items-center gap-1 text-caption text-[var(--eh-text-faint)] hover:text-[var(--eh-text-muted)]"
                  >
                    <Icon name="history" className="h-3 w-3 shrink-0" />
                    <span>{text}</span>
                  </button>
                  {showRecall && snippet && (
                    <div
                      data-testid="memory-attribution-preview"
                      className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5 text-caption text-[var(--eh-text-muted)]"
                    >
                      {snippet}
                    </div>
                  )}
                </div>
              );
            })()}
            {onQuickReply && message.suggestedReplies?.length ? (
              <QuickReplies replies={message.suggestedReplies} onPick={onQuickReply} />
            ) : null}
            {opsReceiptPill}
            {decoratedFooterNode}
          </div>

          <div className="-ml-1.5 contents">{quietActions}</div>
        </div>
      </div>
    </ContextMenu>
  );
}
