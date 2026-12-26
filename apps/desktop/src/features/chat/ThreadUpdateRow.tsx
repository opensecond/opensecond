import { useState } from "react";
import type { AgentRow, AnchorThread, ChatMsg, Issue } from "@/api/types.ts";
import { BotIconMark, CastTile, Icon, Markdown, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CHAT_PROSE } from "./agent/agentSurfaces.ts";
import { openThreadInPane, type ThreadStoreLike } from "./sidebar/openThread.ts";
import { resolveThreadUpdate, type ThreadUpdateAttachment, type ThreadUpdateKind, type ThreadUpdateModel } from "./threadUpdates.ts";

const ROW_BTN =
  "inline-flex min-h-[32px] max-w-full min-w-0 cursor-pointer items-center rounded-[10px] text-left text-chat leading-[22px] text-[var(--eh-text-muted)] transition-opacity active:opacity-60 hover:[&_b]:underline hover:[&_b]:decoration-1 hover:[&_b]:underline-offset-[3px] disabled:cursor-default";
const HIGHLIGHT_RING = "bg-[var(--eh-selected-bg)] ring-2 ring-[var(--eh-text)] transition-all duration-200";

interface AnswerState {
  msgId: number;
  optimisticChoice: string | null;
  submitting: string | null;
  sendError: string | null;
}

function isHtmlReportAttachment(item: ThreadUpdateAttachment): boolean {
  if (item.isHtmlReport) return true;
  const cleanUrl = item.url.split("?")[0]?.split("#")[0]?.toLowerCase() ?? "";
  const cleanName = item.name.trim().toLowerCase();
  return (
    cleanUrl.endsWith(".html") ||
    cleanUrl.endsWith(".htm") ||
    item.url.startsWith("preview://") ||
    cleanName.endsWith(".html") ||
    cleanName.endsWith(".htm")
  );
}

function dmAgentIdOf(agents: readonly AgentRow[] | undefined, roomId: number | undefined, isDirectDm: boolean): string | null {
  if (!isDirectDm) return null;
  return (agents ?? []).find((a) => (a.dmRoomId ?? a.room) === roomId)?.id ?? (roomId === 1 ? "main" : null);
}

function openUpdateThread(
  store: ThreadStoreLike,
  model: ThreadUpdateModel,
  roomId: number | undefined,
  onOpenThread?: (thread: AnchorThread) => void,
): void {
  if (model.threadRoomId == null && model.taskId == null) return;
  if (onOpenThread && model.threadRoomId != null) {
    onOpenThread({
      task: model.taskId ?? 0,
      room: model.threadRoomId,
      key: model.taskKey ?? String(model.taskId ?? model.threadRoomId),
      title: model.title,
      status: model.kind,
      replies: 0,
    });
    return;
  }
  if (model.taskId != null) {
    openThreadInPane(store, { kind: "task", taskId: model.taskId, roomId });
  } else if (model.threadRoomId != null) {
    openThreadInPane(store, { kind: "threadRoom", threadRoomId: model.threadRoomId, hostRoomId: roomId ?? 1 });
  }
}

/** Three status marks only: finished (check), stuck (!), stopped (slash). */
export function ThreadStatusGlyph({ kind }: { kind: "done" | "stuck" | "stopped" }) {
  return (
    <svg width={16} height={16} viewBox="0 0 16 16" fill="none" aria-hidden="true" className="block shrink-0">
      {kind === "done" ? (
        <>
          <circle cx={8} cy={8} r={7.5} fill="var(--eh-success)" />
          <path d="M4.8 8.3L7 10.5L11.3 5.8" stroke="var(--eh-bg)" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : kind === "stuck" ? (
        <>
          <circle cx={8} cy={8} r={7.5} fill="var(--eh-danger)" />
          <path d="M8 4.3V8.7" stroke="var(--eh-bg)" strokeWidth={1.9} strokeLinecap="round" />
          <circle cx={8} cy={11.5} r={1} fill="var(--eh-bg)" />
        </>
      ) : (
        <>
          <circle cx={8} cy={8} r={6.7} stroke="var(--eh-text-faint)" strokeWidth={1.6} />
          <path d="M3.5 12.5L12.5 3.5" stroke="var(--eh-text-faint)" strokeWidth={1.6} />
        </>
      )}
    </svg>
  );
}

function glyphKindFor(kind: ThreadUpdateKind): "done" | "stuck" | "stopped" | null {
  return kind === "done" || kind === "stuck" || kind === "stopped" ? kind : null;
}

function AttachmentList({
  messageId,
  items,
  className,
  store,
  onOpenReport,
  onOpenExternal,
  onOpenLink,
}: {
  messageId: number;
  items: readonly ThreadUpdateAttachment[];
  className: string;
  store: ReturnType<typeof useWorkspaceStoreApi>;
  onOpenReport: (title: string, url: string) => void;
  onOpenExternal: (url: string) => void;
  onOpenLink?: (href: string) => void;
}) {
  if (items.length === 0) return null;
  return (
    <div className={className}>
      {items.map((item, idx) => (
        <button
          key={`${item.url}-${idx}`}
          type="button"
          data-testid={`thread-update-att-${messageId}-${idx}`}
          disabled={!item.url}
          onClick={() => {
            if (!item.url) return;
            if (isHtmlReportAttachment(item)) {
              onOpenReport(item.name, item.url);
              return;
            }
            if (/^opensecond:\/\//i.test(item.url)) {
              (onOpenLink ?? onOpenExternal)(item.url);
              return;
            }
            if (item.kind === "file" || item.file != null || item.url.startsWith("/")) {
              store.getState().openFileViewer(item.file ?? { name: item.name, url: item.url, kind: item.fileKind ?? "file" }, "modal");
              return;
            }
            onOpenExternal(item.url);
          }}
          className="inline-flex h-[40px] max-w-full cursor-pointer items-center gap-2 rounded-[12px] border border-[var(--eh-border)] px-[13px] text-tab font-semibold text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)] disabled:cursor-default disabled:opacity-60"
        >
          <Icon name={item.kind === "link" ? "link" : "file-text"} className="h-[17px] w-[17px] shrink-0" aria-hidden="true" />
          <span className="truncate">{item.name}</span>
        </button>
      ))}
    </div>
  );
}

export interface ThreadUpdateRowProps {
  message: ChatMsg;
  roomId?: number;
  isDirectDm?: boolean;
  isHighlighted?: boolean;
  isLatestAskForThread?: boolean;
  onOpenThread?: (thread: AnchorThread) => void;
  onOpenReport: (title: string, url: string) => void;
  onOpenExternal: (url: string) => void;
  onOpenLink?: (href: string) => void;
  resolveTaskTitle?: (taskId: number) => string | undefined;
}

/**
 * Single calm row or single amber question card for a parent-chat thread update on Mac.
 * Replaces the legacy pill + bubble + branch chip triple render.
 */
export function ThreadUpdateRow({
  message,
  roomId,
  isDirectDm = false,
  isHighlighted = false,
  isLatestAskForThread = true,
  onOpenThread,
  onOpenReport,
  onOpenExternal,
  onOpenLink,
  resolveTaskTitle,
}: ThreadUpdateRowProps) {
  const store = useWorkspaceStoreApi();
  const issues = useWorkspace((s) => s.state?.issues);
  const agents = useWorkspace((s) => s.state?.agents);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const [answerState, setAnswerState] = useState<AnswerState | null>(null);
  const currentAnswer = answerState?.msgId === message.id ? answerState : null;
  const optimisticChoice = currentAnswer?.optimisticChoice ?? null;
  const submitting = currentAnswer?.submitting ?? null;
  const sendError = currentAnswer?.sendError ?? null;

  const dmAgentId = dmAgentIdOf(agents, roomId, isDirectDm);
  const model = resolveThreadUpdate({ message, issues, agents, rooms, isDirectDm, dmAgentId, isLatestAskForThread });
  const canOpen = model.threadRoomId != null || model.taskId != null;
  const openThread = () => openUpdateThread(store, model, roomId, onOpenThread);
  const showFace = !model.hideAgent && model.agentRole !== null;

  const handleAnswer = (choiceValue: string, displayLabel: string) => {
    if (submitting !== null) return;
    const targetMsgId = message.id;
    setAnswerState({ msgId: targetMsgId, optimisticChoice: displayLabel, submitting: choiceValue, sendError: null });
    const send = async () => {
      const state = store.getState();
      const isPreview = state.connectionMode === "preview";
      const client = isPreview ? null : state.getClient();
      if (!isPreview && !client) {
        throw new Error("Offline");
      }
      if (model.taskId != null) {
        const { decideIssue } = await import("@/features/issues/decideIssue.ts");
        await decideIssue(store, { taskId: model.taskId, threadRoom: model.threadRoomId }, choiceValue);
        return;
      }
      if (model.threadRoomId == null) {
        throw new Error("Missing thread target");
      }
      if (isPreview) return;
      await client!.steerThread(model.threadRoomId, { text: choiceValue, files: [] });
      await store.getState().refreshRoomState();
    };
    send()
      .catch(() => {
        setAnswerState((prev) =>
          prev?.msgId === targetMsgId
            ? { msgId: targetMsgId, optimisticChoice: null, submitting: null, sendError: "Could not send. Try again" }
            : prev,
        );
      })
      .finally(() => {
        setAnswerState((prev) => (prev?.msgId === targetMsgId && prev.submitting !== null ? { ...prev, submitting: null } : prev));
      });
  };

  const effectiveChosen = optimisticChoice ?? model.chosenAnswer;
  if (effectiveChosen) {
    return (
      <button
        type="button"
        data-testid={`thread-update-row-${message.id}`}
        data-message-id={message.id}
        onClick={openThread}
        disabled={!canOpen}
        aria-label={`You chose ${effectiveChosen}: ${model.title}. Opens the thread`}
        className={cn(ROW_BTN, showFace ? "gap-[18px] pl-[5px]" : "gap-2 pl-0", isHighlighted && HIGHLIGHT_RING)}
      >
        {showFace && model.agentRole && <BotIconMark role={model.agentRole} size={24} />}
        <span className="min-w-0 truncate">
          {"You chose "}
          <b className="font-semibold tracking-[-0.018em] text-[var(--eh-text)]">{effectiveChosen}</b>
          {` for ${model.title}`}
        </span>
      </button>
    );
  }

  if (model.kind === "ask") {
    const hasButtons = model.options.length > 0;
    const questionText = model.question ?? model.title;
    const prompt = (
      <>
        <h3 className="mt-1.5 text-header leading-[22px] font-semibold tracking-[-0.022em] text-[var(--eh-text)]">{questionText}</h3>
        {model.why && <p className="mt-1 text-chat leading-[21px] text-[var(--eh-text-muted)]">{model.why}</p>}
      </>
    );
    return (
      <div
        data-testid={`thread-update-card-${message.id}`}
        data-message-id={message.id}
        role="group"
        aria-label={questionText}
        style={{ backgroundColor: "var(--eh-sun-soft)", borderColor: "color-mix(in srgb, var(--eh-sun) 38%, transparent)" }}
        className={cn(
          "max-w-[560px] rounded-[var(--eh-radius-lg)] border px-[18px] pt-[12px] pb-[18px]",
          showFace ? "ml-[47px]" : "ml-0",
          isHighlighted && "ring-2 ring-[var(--eh-text)] transition-all duration-200",
        )}
      >
        <button
          type="button"
          data-testid={`thread-update-card-header-${message.id}`}
          onClick={openThread}
          disabled={!canOpen}
          aria-label={
            showFace && model.agentName
              ? `${model.agentName} asks about ${model.title}. Opens the thread`
              : `${model.title}. Opens the thread`
          }
          className="flex min-h-[30px] w-full cursor-pointer items-center gap-[9px] rounded-[8px] text-left text-body leading-[20px] transition-opacity active:opacity-60 disabled:cursor-default"
        >
          {showFace && model.agentRole && (
            <>
              <BotIconMark role={model.agentRole} size={22} />
              <span className="shrink-0 font-semibold whitespace-nowrap text-[var(--eh-sun-text)]">{`${model.agentName} asks`}</span>
            </>
          )}
          <span className="min-w-0 flex-1 truncate text-[var(--eh-text-muted)]">{model.title}</span>
          <Icon name="chevron-right" className="h-[15px] w-[15px] shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
        </button>

        {hasButtons ? (
          prompt
        ) : (
          <button
            type="button"
            onClick={openThread}
            disabled={!canOpen}
            className="block w-full cursor-pointer text-left disabled:cursor-default"
          >
            {prompt}
          </button>
        )}

        {hasButtons && (
          <div className="mt-[13px] flex flex-wrap gap-2">
            {model.options.map((opt, idx) => (
              <button
                key={`${opt.choiceValue}-${idx}`}
                type="button"
                disabled={submitting !== null}
                data-testid={`thread-update-option-${message.id}-${idx}`}
                onClick={() => handleAnswer(opt.choiceValue, opt.label)}
                className={cn(
                  "inline-flex min-h-[40px] cursor-pointer items-center justify-between gap-3 rounded-[24px] px-[18px] py-[6px] text-left text-chat leading-[19px] font-semibold transition-transform active:scale-[0.985] disabled:opacity-70",
                  opt.recommended
                    ? "border border-transparent bg-[var(--eh-sun)] text-[var(--eh-sun-ink)] hover:bg-[var(--eh-sun-hover)]"
                    : "border border-[var(--eh-border)] bg-transparent text-[var(--eh-text)] hover:bg-[var(--eh-hover)]",
                )}
              >
                <span>{opt.label}</span>
                {opt.detail && (
                  <span
                    className={cn(
                      "text-tab font-medium",
                      opt.recommended ? "text-[var(--eh-sun-ink)] opacity-80" : "text-[var(--eh-text-muted)]",
                    )}
                  >
                    {opt.detail}
                  </span>
                )}
              </button>
            ))}
          </div>
        )}

        {sendError && (
          <p data-testid={`thread-update-error-${message.id}`} className="mt-2 text-list font-medium text-[var(--eh-danger)]">
            {sendError}
          </p>
        )}
      </div>
    );
  }

  const glyph = glyphKindFor(model.kind);
  const titleSpan = (compact?: boolean) => (
    <span className={cn("min-w-0 truncate", compact && "-mr-[9px]")}>
      {`${model.lead} `}
      <b className="font-semibold tracking-[-0.018em] text-[var(--eh-text)]">{model.title}</b>
    </span>
  );

  if (model.realWords) {
    return (
      <div
        data-testid={`thread-update-result-${message.id}`}
        data-message-id={message.id}
        className={cn("flex w-full items-start gap-[13px]", isHighlighted && cn("rounded-[12px] p-1.5", HIGHLIGHT_RING))}
      >
        {showFace && model.agentRole && <CastTile role={model.agentRole} size={34} radius={10} />}
        <div className="flex min-w-0 flex-1 flex-col items-start gap-0.5">
          <button
            type="button"
            data-testid={`thread-update-row-${message.id}`}
            onClick={openThread}
            disabled={!canOpen}
            aria-label={`${model.lead}: ${model.title}. Opens the thread`}
            className={cn(ROW_BTN, "min-h-[26px] gap-2")}
          >
            {titleSpan()}
            {glyph && <ThreadStatusGlyph kind={glyph} />}
          </button>
          <div className="w-full min-w-0 text-[var(--eh-text)]">
            <Markdown
              source={model.realWords}
              onOpenLink={onOpenLink ?? onOpenExternal}
              taskRefs
              resolveTaskTitle={resolveTaskTitle}
              className={CHAT_PROSE}
            />
            <AttachmentList
              messageId={message.id}
              items={model.attachments}
              className="mt-2 flex flex-wrap gap-2"
              store={store}
              onOpenReport={onOpenReport}
              onOpenExternal={onOpenExternal}
              onOpenLink={onOpenLink}
            />
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col items-start gap-1">
      <button
        type="button"
        data-testid={`thread-update-row-${message.id}`}
        data-message-id={message.id}
        onClick={openThread}
        disabled={!canOpen}
        aria-label={`${model.lead}: ${model.title}. Opens the thread`}
        className={cn(ROW_BTN, showFace ? "gap-[18px] pl-[5px]" : "gap-2 pl-0", isHighlighted && HIGHLIGHT_RING)}
      >
        {showFace && model.agentRole && <BotIconMark role={model.agentRole} size={24} />}
        {titleSpan(showFace)}
        {glyph && <ThreadStatusGlyph kind={glyph} />}
      </button>

      {model.kind === "stuck" && model.reason && (
        <p
          data-testid={`thread-update-reason-${message.id}`}
          className={cn("text-body leading-[20px] text-[var(--eh-text-muted)]", showFace ? "pl-[47px]" : "pl-0")}
        >
          {model.reason}
        </p>
      )}

      <AttachmentList
        messageId={message.id}
        items={model.attachments}
        className={cn("mt-0.5 flex flex-wrap gap-2", showFace ? "pl-[47px]" : "pl-0")}
        store={store}
        onOpenReport={onOpenReport}
        onOpenExternal={onOpenExternal}
        onOpenLink={onOpenLink}
      />
    </div>
  );
}

export interface ThreadUpdateFoldProps {
  id: string;
  msgs: readonly ChatMsg[];
  issues?: readonly Issue[];
  roomId?: number;
  isDirectDm?: boolean;
  isHighlighted?: boolean;
  highlightedMessageId?: number | null;
  onOpenThread?: (thread: AnchorThread) => void;
}

/** Three or more bare finished thread updates folded into one expandable calm row on Mac. */
export function ThreadUpdateFold({
  id,
  msgs,
  issues,
  roomId,
  isDirectDm = false,
  isHighlighted = false,
  highlightedMessageId = null,
  onOpenThread,
}: ThreadUpdateFoldProps) {
  const store = useWorkspaceStoreApi();
  const agents = useWorkspace((s) => s.state?.agents);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const [openForId, setOpenForId] = useState<string | null>(null);
  const open = openForId === id || Boolean(isHighlighted);

  const dmAgentId = dmAgentIdOf(agents, roomId, isDirectDm);
  const items = msgs.map((message) => ({
    message,
    model: resolveThreadUpdate({ message, issues, agents, rooms, isDirectDm, dmAgentId }),
  }));
  const faces = items.filter((item) => !item.model.hideAgent && item.model.agentRole !== null).slice(0, 3);

  return (
    <div
      data-testid={`thread-update-fold-${id}`}
      className={cn("flex flex-col items-start", isHighlighted && cn("rounded-[12px] p-1.5", HIGHLIGHT_RING))}
    >
      <button
        type="button"
        data-testid={`thread-update-fold-toggle-${id}`}
        onClick={() => setOpenForId((cur) => (cur === id ? null : id))}
        aria-expanded={open}
        aria-label={`${msgs.length} finished. Shows them`}
        className={cn(ROW_BTN, "gap-[18px] pl-[5px]")}
      >
        {faces.length > 0 && (
          <span className="-mr-[7px] -ml-[5px] flex shrink-0 items-center">
            {faces.map((item, idx) => (
              <span key={item.message.id} className={cn("block", idx > 0 && "-ml-2")}>
                <BotIconMark role={item.model.agentRole!} size={24} />
              </span>
            ))}
          </span>
        )}
        <b className="font-semibold tracking-[-0.018em] text-[var(--eh-text)]">{`${msgs.length} finished`}</b>
        <ThreadStatusGlyph kind="done" />
        <Icon
          name="chevron-down"
          className={cn("h-4 w-4 shrink-0 text-[var(--eh-text-muted)] transition-transform duration-150", open && "rotate-180")}
          aria-hidden="true"
        />
      </button>

      {open && (
        <div data-testid={`thread-update-fold-list-${id}`} className="flex w-full flex-col items-start pt-1">
          {items.map(({ message, model }) => {
            const showFace = !model.hideAgent && model.agentRole !== null;
            const canOpen = model.threadRoomId != null || model.taskId != null;
            const label =
              showFace && model.agentName ? `${model.agentName}: ${model.title}. Opens the thread` : `${model.title}. Opens the thread`;
            return (
              <button
                key={message.id}
                type="button"
                data-testid={`thread-update-fold-item-${message.id}`}
                onClick={() => openUpdateThread(store, model, roomId, onOpenThread)}
                disabled={!canOpen}
                aria-label={label}
                className={cn(
                  ROW_BTN,
                  showFace ? "gap-[18px] pl-[5px]" : "gap-2 pl-0",
                  highlightedMessageId === message.id && HIGHLIGHT_RING,
                )}
              >
                {showFace && model.agentRole && <BotIconMark role={model.agentRole} size={24} />}
                <span className="min-w-0 truncate">
                  {showFace && model.agentName ? `${model.agentName} ` : ""}
                  <b className="font-semibold tracking-[-0.018em] text-[var(--eh-text)]">{model.title}</b>
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
