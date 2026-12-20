import { Suspense, lazy, useCallback, useState } from "react";
import type { AnchorThread, ChatFile, ChatMsg, MessageRef } from "@/api/types.ts";
import { parseDeepLink, type DesktopRoute } from "@/app/routes.ts";
import { Badge, ContextMenu, IconButton, LivingEmberMark, Markdown, cn, useToast, type MenuEntry, Icon } from "@/design-system/index.ts";
import type { ReplyTarget } from "@/state/workspaceStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CHAT_PROSE, recapLabel } from "./agent/agentSurfaces.ts";
import { RecapLine, WorkedRecap } from "./agent/ThreadMarks.tsx";
import { MessageAttachments } from "./MessageAttachments.tsx";
import { ProposalCards } from "./ProposalCards.tsx";
import { QuickReplies } from "./QuickReplies.tsx";
import { EventBatch } from "./EventBatch.tsx";
import { isRollup } from "./eventRows.ts";
import { buildExtraMessageMenuEntries, formatForPasting } from "./messageExtraActions.ts";
import { QuoteCard } from "./QuoteCard.tsx";
import { canQuoteMessage, readDomMessageSelection } from "./quoteSelection.ts";
import { messageQuotesOf } from "./quoteTargets.ts";

const LazyMessageBlocks = lazy(() => import("./MessageBlocks.tsx").then((m) => ({ default: m.MessageBlocks })));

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
}: MessageBubbleProps) {
  const store = useWorkspaceStoreApi();
  const issues = useWorkspace((s) => s.state?.issues);
  const { pushToast } = useToast();
  const [copied, setCopied] = useState(false);
  const resolveTaskTitle = useCallback((taskId: number) => issues?.find((issue) => issue.id === taskId)?.title, [issues]);

  if (message.event && !isRollup(message)) {
    return <EventBatch text={message.text} noticer={authorLabel} ids={[message.id]} isHighlighted={isHighlighted} />;
  }

  const handleLink = (href: string) => {
    if (isHtmlReportTarget(href)) {
      const label = href.split("/").pop()?.split("?")[0] ?? "HTML Report";
      onOpenReport(label, href);
      return;
    }
    if (href.startsWith("opensecond://")) {
      const parsed = parseDeepLink(href);
      if (parsed) {
        if (parsed.importTeammate) {
          store.getState().handleDeepLink(href);
          return;
        }
        onNavigate(parsed.route);
        if (parsed.route.kind === "room" && parsed.draftText) {
          store.getState().setDraft(parsed.route.roomId, parsed.draftText);
        }
      }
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
      onNavigate({ kind: "task", taskId: ref.task });
      return;
    }
    if (ref.kind === "thread") {
      if (typeof ref.task === "number") {
        onNavigate({ kind: "task", taskId: ref.task });
        return;
      }
      if (typeof ref.room === "number") {
        onNavigate({ kind: "room", roomId: ref.room });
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
    entries.push(
      ...buildExtraMessageMenuEntries({
        message,
        onCopyLink: (url) => {
          if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
            navigator.clipboard.writeText(url).catch(() => undefined);
          }
          pushToast({ title: "Link copied", tone: "info" });
        },
        onExplainSimply,
        onBranchAsTask,
      }),
    );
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

  const sharedAttachments = (
    <MessageAttachments
      files={message.files}
      xReplies={message.xReplies}
      mine={message.mine}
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
    <div className="flex flex-col items-start gap-1.5 pt-0.5">
      {message.threads.map((t) => {
        const hasPlan = typeof t.planTotal === "number" && t.planTotal > 0;
        const stepLabel = hasPlan ? `${t.planDone ?? 0} of ${t.planTotal} steps` : null;
        const replyLabel = t.replies > 0 ? `${t.replies} ${t.replies === 1 ? "reply" : "replies"}` : null;
        const testIdKey = t.task > 0 ? t.task : t.room;
        return (
          <button
            key={`${t.task}-${t.room}`}
            type="button"
            data-testid={`anchor-thread-${testIdKey}`}
            onClick={() => {
              if (onOpenThread) {
                onOpenThread(t);
                return;
              }
              if (t.task > 0) onNavigate({ kind: "task", taskId: t.task });
              else onNavigate({ kind: "room", roomId: t.room });
            }}
            className="inline-flex max-w-full items-center gap-1.5 rounded-[var(--eh-radius-row)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-2.5 py-1 text-caption text-[var(--eh-text-muted)] transition-colors duration-150 hover:border-[var(--eh-border)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
          >
            <span aria-hidden="true" className="shrink-0 text-[var(--eh-text-faint)]">
              ↳
            </span>
            <span className="max-w-[200px] truncate font-medium text-[var(--eh-text)]">{t.title}</span>
            {t.status === "working" ? (
              <>
                <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                  ·
                </span>
                <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-success)]" />
                <span>Working</span>
                {stepLabel && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span className="tabular-nums">{stepLabel}</span>
                  </>
                )}
                {!stepLabel && replyLabel && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span>{replyLabel}</span>
                  </>
                )}
              </>
            ) : t.status === "waiting" ? (
              <>
                <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                  ·
                </span>
                <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-warn)]" />
                <span className="text-[var(--eh-warn-text)]">Waiting on you</span>
                {stepLabel && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span className="tabular-nums">{stepLabel}</span>
                  </>
                )}
              </>
            ) : t.status === "done" ? (
              <>
                <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                  ·
                </span>
                <span>Resolved</span>
                {replyLabel && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span>{replyLabel}</span>
                  </>
                )}
              </>
            ) : (
              <>
                {replyLabel && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span>{replyLabel}</span>
                  </>
                )}
                {t.live && (
                  <>
                    <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                      ·
                    </span>
                    <span className="truncate">{t.live}</span>
                  </>
                )}
              </>
            )}
            <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
              ·
            </span>
            <span className="shrink-0 whitespace-nowrap text-[var(--eh-text-muted)]">Open thread →</span>
          </button>
        );
      })}
    </div>
  );

  const statusBadges = (isPinned || message.rollup) && (
    <div className="flex flex-wrap items-center gap-1.5">
      {message.rollup && (
        <Badge
          tone={
            message.rollup.trigger === "done"
              ? "success"
              : message.rollup.trigger === "blocked" || message.rollup.trigger === "ask"
                ? "warn"
                : "accent"
          }
          variant="soft"
          data-testid={`rollup-badge-${message.id}`}
        >
          {`Roll-up · ${message.rollup.key} · ${message.rollup.trigger}`}
        </Badge>
      )}
      {isPinned && (
        <Badge tone="accent" variant="soft" data-testid={`pinned-badge-${message.id}`}>
          <Icon name="pin" weight="fill" className="mr-1 h-2.5 w-2.5" />
          Pinned
        </Badge>
      )}
    </div>
  );

  // Quiet actions (time, copy, quote): persisted turns only, revealed on hover or focus. Pin and
  // branch live in the context menu.
  const quietActions = (
    <div
      data-testid={`message-footer-${message.id}`}
      className="flex items-center gap-0.5 opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100"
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
            "group flex flex-col items-end gap-1 rounded-[var(--eh-radius-md)] transition-all duration-200",
            isHighlighted && "bg-[var(--eh-selected-bg)] px-2 ring-2 ring-[var(--eh-text)]",
          )}
        >
          <div
            data-testid={`user-bubble-${message.id}`}
            className="flex max-w-[70%] min-w-0 flex-col gap-2 rounded-[var(--eh-radius-bubble)] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2 shadow-[var(--eh-shadow-xs)] text-[var(--eh-text)]"
          >
            {sharedQuoteBlock}
            {message.text && (
              <Markdown
                source={message.text}
                onOpenLink={handleLink}
                taskRefs
                resolveTaskTitle={resolveTaskTitle}
                mentions={mentions}
                className={CHAT_PROSE}
              />
            )}
            {sharedAttachments}
            {sharedRefs}
            {sharedThreads}
          </div>
          {statusBadges}

          {quietActions}
        </div>
      </ContextMenu>
    );
  }

  // Every assistant turn starts on a quiet landmark: the ember mark, its name and the time.
  const turnHead = (
    <div data-testid={`assistant-turn-head-${message.id}`} className="flex min-w-0 items-center gap-2">
      <LivingEmberMark size={16} state="idle" />
      <span className="text-caption font-semibold text-[var(--eh-text)]">{authorLabel}</span>
      {message.time && <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{message.time}</span>}
    </div>
  );

  return (
    <ContextMenu items={buildMenuItems} aria-label="Message actions">
      <div
        data-message-id={message.id}
        data-chat-role="assistant"
        data-testid={`chat-message-${message.id}`}
        className={cn(
          "group flex w-full flex-col items-start gap-1.5 rounded-[var(--eh-radius-md)] transition-all duration-200",
          isHighlighted && "bg-[var(--eh-selected-bg)] px-2.5 ring-2 ring-[var(--eh-text)]",
        )}
      >
        {message.trace ? (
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
              <LazyMessageBlocks blocks={message.blocks} roomId={roomId ?? 1} onNavigate={onNavigate} onOpenExternal={onOpenExternal} />
            </Suspense>
          ) : null}
          {onQuickReply && message.suggestedReplies?.length ? (
            <QuickReplies replies={message.suggestedReplies} onPick={onQuickReply} />
          ) : null}
        </div>

        <div className="-ml-1.5">{quietActions}</div>
      </div>
    </ContextMenu>
  );
}
