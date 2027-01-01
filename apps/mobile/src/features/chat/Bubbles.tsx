import type { ClientKernel } from "@opensecond/client-kernel";
import { isValidElement, memo, useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { formatFoldedWorkSummary } from "@opensecond/client-sync/chatMotions";
import type { PullBackCheckMessage } from "@opensecond/client-sync/scheduledAndGestures";
import {
  type ActionPromptBlockData,
  type BotHatchedBlockData,
  type MemoryAttributionItem,
} from "@opensecond/client-sync/mentionsAndActions";
import type {
  AgentRow,
  AnchorThread,
  ChatFile,
  ChatQuote,
  DecisionCardBlock,
  DelegationGroupBlock,
  IncidentReportBlock,
  MessageBlock,
  MessageRef,
  RollupMeta,
  TaskStatus,
  TraceSummary,
} from "@/api";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { avatarTileBg } from "@/features/agents/spaceTeammates";
import { ServerImage } from "@/features/files/ServerImage";
import { CHAT_THUMB_WIDTH_SINGLE } from "@/features/files/serverImageLoader";
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary";
import { PluginSlot } from "@/plugins/PluginSlot";
import {
  matchMessageDecorators,
  renderIsolatedContribution,
  useMessageDecorators,
  type MobileMessageDecoratorContext,
  type MobileMessageDecoratorEntry,
} from "@/plugins/contributions";
import { resolveMobileKernelMessageBlockRenderer } from "@/plugins/kernel";
import { useTheme, type CastRole } from "@/theme";
import { Face, Icon, Markdown, TeammateAvatar, Text, type MentionMeta } from "@/ui";
import { buildMarkdownCacheKey, getCachedBlocks, type Block } from "@/ui/markdownParse";
import { AnchorThreadLine } from "./AnchorThreadLine";
import { Attachments } from "./Attachments";
import { userBubbleSurface } from "./agentSurfaces";
import { chatInk } from "./chatCard";
import { assistantSurfaceStyle, bubbleRadii, warmAssistantSurface, warmUserBubble } from "./chatSurface";
import { DelegationGroupCard } from "./DelegationGroupCard";
import { IncidentReportCard } from "./IncidentReportCard";
import { InlineDecisionCard } from "./InlineDecisionCard";
import { OpsReportReceiptPill } from "./OpsReportReceiptPill";
import { getIncidentReportBlock, getOpsReportReceiptBlock } from "./opsBlocks";
import {
  IssueCardBlockView,
  IssueDuplicateBlockView,
  IssueListBlockView,
  type IssueCardBlockData,
  type IssueDuplicateBlockData,
  type IssueListBlockData,
} from "./IssueBlocks";
import {
  ActionPromptBlockView,
  BotHatchedBlockView,
  MemoryAttributionLine,
  SpawnedThreadBlockView,
  parseActionPromptBlock,
  parseBotHatchedBlock,
  parseMemoryAttributions,
  parseSpawnedThreadBlock,
} from "./Phase3Blocks";
import { QuoteView } from "./QuoteView";
import { PullBackAction } from "./PullBackAction";
import { messageQuotesOf } from "./quoteSelection";
import { RefChips } from "./RefChips";
import { ThreadUpdateRow } from "./ThreadUpdateRow";
import { TraceRow } from "./TraceRow";
import { useWarmChat } from "./warmChat";

export interface MobileMessageBlockRendererContext {
  readonly block: MessageBlock;
  readonly index: number;
  readonly messageId?: number;
  readonly agents?: readonly AgentRow[];
  readonly onOpenThread?: (room: number) => void;
  readonly onCancelDelegation?: (parentThreadId: number) => void | Promise<void>;
  readonly onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
  readonly onPickIssueDecision?: (taskId: number, threadRoom: number | null, choice: string) => void;
  readonly onResolveDuplicate?: (messageId: number, action: "merge" | "create_new") => void;
  readonly onJumpToRoomMessage?: (roomId: number, messageId: number) => void;
  readonly onReportAgainFromCard?: (block: IncidentReportBlock) => void;
}

export type MobileMessageBlockRenderer = (ctx: MobileMessageBlockRendererContext) => ReactNode;

const mobileMessageBlockRenderers = new Map<string, MobileMessageBlockRenderer>();

/** Registers a pluggable renderer for a message block `kind` on Mobile. Returns an unregister function. */
export function registerMobileMessageBlockRenderer(kind: string, renderer: MobileMessageBlockRenderer): () => void {
  mobileMessageBlockRenderers.set(kind, renderer);
  return () => {
    if (mobileMessageBlockRenderers.get(kind) === renderer) {
      mobileMessageBlockRenderers.delete(kind);
    }
  };
}

function isRenderableReactNode(value: unknown): value is ReactNode {
  if (value === null || value === undefined || typeof value === "boolean" || typeof value === "string" || typeof value === "number") {
    return true;
  }
  if (isValidElement(value)) return true;
  return Array.isArray(value) && value.every(isRenderableReactNode);
}

/** Returns the registered pluggable renderer for a message block `kind` on Mobile, if any. */
export function getMobileMessageBlockRenderer(kind: string): MobileMessageBlockRenderer | undefined {
  return mobileMessageBlockRenderers.get(kind);
}

registerMobileMessageBlockRenderer("incident_report", ({ block, onJumpToRoomMessage, onReportAgainFromCard }) => (
  <IncidentReportCard
    block={block.payload as IncidentReportBlock}
    onJumpToMessage={onJumpToRoomMessage}
    onReportAgain={onReportAgainFromCard}
  />
));
registerMobileMessageBlockRenderer("issue_card", ({ block, index, onOpenIssueThread, onPickIssueDecision }) => {
  const payload = block.payload as IssueCardBlockData;
  return (
    <IssueCardBlockView
      key={`${block.kind}-${payload.taskId}-${index}`}
      block={payload}
      onOpen={onOpenIssueThread}
      onPickOption={onPickIssueDecision}
    />
  );
});
registerMobileMessageBlockRenderer("issue_list", ({ block, index, onOpenIssueThread }) => (
  <IssueListBlockView key={`${block.kind}-${index}`} block={block.payload as IssueListBlockData} onOpen={onOpenIssueThread} />
));
registerMobileMessageBlockRenderer("issue_duplicate", ({ block, index, messageId, onResolveDuplicate }) =>
  messageId !== undefined ? (
    <IssueDuplicateBlockView
      key={`${block.kind}-${messageId}-${index}`}
      messageId={messageId}
      block={block.payload as IssueDuplicateBlockData}
      onResolve={onResolveDuplicate}
    />
  ) : null,
);

export interface BubbleProps {
  messageId?: number;
  at?: string | null;
  updatedAt?: string | null;
  text: string;
  files?: readonly ChatFile[] | null;
  reply?: ChatQuote | null;
  quotes?: readonly ChatQuote[] | null;
  threads?: readonly AnchorThread[] | null;
  onOpenThread?: (room: number) => void;
  onLink: (url: string) => void;
  /** A long press: reply, copy. */
  onMenu?: () => void;
  /** A tap on the quote: up to the message it answers. */
  onQuote?: (id: number) => void;
  /** Whether this message is pinned in the room. */
  pinned?: boolean;
  /** Whether this bubble was just jumped to from a quote or pin bar. */
  highlighted?: boolean;
  /** Rich mention metadata for rendering warm accent-tinted inline mention chips. */
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  /** Structured blocks attached to the message (incident cards / report receipts). */
  blocks?: readonly MessageBlock[] | null;
  /** Device-local offline/review/failed Ops report entry for this message. */
  localOpsReport?: LocalOpsReportEntry | null;
  /** True when the server is unreachable (distinct from no internet). */
  serverUnreachable?: boolean;
  /** Navigates across rooms and scrolls to `messageId` (used by report receipts and incident cards). */
  onJumpToRoomMessage?: (roomId: number, messageId: number) => void;
  /** Opens the Report to Ops sheet for a local review item. */
  onOpenOpsReview?: () => void;
  /** Retries a failed local Ops report in place. */
  onRetryOpsReport?: () => void;
  /** Opens the Report to Ops sheet from a resolved incident card. */
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  /** Full message list used to decide whether this own message can still be pulled back. */
  allMessages?: readonly PullBackCheckMessage[];
  /** Recalls an own message before the assistant replies, restoring its text to the composer. */
  onPullBack?: (messageId: number) => void | Promise<void>;
  /** Current room id forwarded to `messageDecorators` and `chat_message_action` slot plugins. */
  roomId?: number;
  /** Pre-resolved `messageDecorators` passed from `MessageList` to avoid per-bubble kernel subscriptions. */
  messageDecorators?: readonly MobileMessageDecoratorEntry[];
  /** Optional client kernel override for testing. */
  kernel?: ClientKernel;
}

function MessageDecoratorFooters({
  context,
  messageDecorators,
  kernel,
}: {
  context: MobileMessageDecoratorContext;
  messageDecorators?: readonly MobileMessageDecoratorEntry[];
  kernel?: ClientKernel;
}) {
  const subscribed = useMessageDecorators(kernel);
  const decorators = messageDecorators ?? subscribed;
  if (decorators.length === 0) return null;
  const matched = matchMessageDecorators(decorators, context);
  if (matched.length === 0) return null;
  const rendered: ReactNode[] = [];
  for (const entry of matched) {
    if (!entry.value.renderFooter) continue;
    const node = renderIsolatedContribution(
      entry.pluginId,
      `message-decorator-footer:${entry.id}`,
      () => entry.value.renderFooter!(context),
      true,
    );
    if (node !== null) rendered.push(node);
  }
  if (rendered.length === 0) return null;
  return <>{rendered}</>;
}

function PinBadge() {
  const { colors } = useTheme();
  return (
    <View style={styles.pinBadge}>
      <Icon name="pin" size={11} color={colors.accent} />
      <Text variant="caption" weight="600" style={{ color: colors.accent }}>
        Pinned
      </Text>
    </View>
  );
}

const EMPTY_BLOCKS: readonly Block[] = [];

function InlineCrossfadeImage({ path, alt }: { path: string; alt: string }) {
  const { colors } = useTheme();
  const [loaded, setLoaded] = useState(false);
  const handleImageSize = useCallback(() => {
    setLoaded(true);
  }, []);
  return (
    <View style={styles.inlineImageFrame}>
      <ServerImage
        path={path}
        thumbWidth={CHAT_THUMB_WIDTH_SINGLE}
        style={styles.inlineImage}
        resizeMode="contain"
        accessibilityLabel={alt || "Picture"}
        onImageSize={handleImageSize}
      />
      {!loaded ? (
        <View
          testID="mobile-inline-image-veil"
          pointerEvents="none"
          style={[styles.inlineImageVeil, { backgroundColor: colors.surfaceRaised }]}
        />
      ) : null}
    </View>
  );
}

function inlineImage(url: string, alt: string): ReactNode {
  return <InlineCrossfadeImage path={url} alt={alt} />;
}

function BubbleQuotesStrip({
  quotes,
  onBubble,
  onQuote,
}: {
  quotes: readonly ChatQuote[];
  onBubble: boolean;
  onQuote?: (id: number) => void;
}) {
  const { spacing } = useTheme();
  if (quotes.length === 0) return null;
  // Quotes that carry comments stack full width, each comment under its own excerpt.
  if (quotes.some((quote) => quote.comment)) {
    return (
      <View testID="bubble-quotes-stack" style={{ gap: spacing.sm }}>
        {quotes.map((quote, index) => (
          <Pressable
            key={`${quote.id}-${index}`}
            onPress={onQuote ? () => onQuote(quote.id) : undefined}
            accessibilityRole={onQuote ? "button" : undefined}
            accessibilityHint="Shows the message it replies to"
          >
            <QuoteView quote={quote} onBubble={onBubble} wide />
          </Pressable>
        ))}
      </View>
    );
  }
  if (quotes.length === 1) {
    const quote = quotes[0]!;
    return (
      <Pressable
        onPress={onQuote ? () => onQuote(quote.id) : undefined}
        accessibilityRole={onQuote ? "button" : undefined}
        accessibilityHint="Shows the message it replies to"
        style={styles.singleQuote}
      >
        <QuoteView quote={quote} onBubble={onBubble} />
      </Pressable>
    );
  }
  return (
    <ScrollView
      horizontal
      showsHorizontalScrollIndicator={false}
      nestedScrollEnabled
      testID="bubble-quotes-scroll"
      contentContainerStyle={{ gap: spacing.sm }}
    >
      {quotes.map((quote, index) => (
        <Pressable
          key={`${quote.id}-${index}`}
          onPress={onQuote ? () => onQuote(quote.id) : undefined}
          accessibilityRole={onQuote ? "button" : undefined}
          accessibilityHint="Shows the message it replies to"
        >
          <QuoteView quote={quote} onBubble={onBubble} />
        </Pressable>
      ))}
    </ScrollView>
  );
}

/**
 * Your words: an r22 bubble on the right in the 14.5/22 chat voice, the message it answers quoted on top; in the warm look
 * warm sand with its tail corner at the bottom right, up to 80% of the column (70% in the theme's own look).
 */
export const UserBubble = memo(function UserBubble({
  messageId,
  at,
  updatedAt,
  text,
  files,
  reply,
  quotes,
  threads,
  onOpenThread,
  onLink,
  onMenu,
  onQuote,
  pinned,
  highlighted,
  mentions,
  onMentionPress,
  blocks,
  localOpsReport,
  serverUnreachable,
  onJumpToRoomMessage,
  onOpenOpsReview,
  onRetryOpsReport,
  onReportAgainFromCard,
  allMessages,
  onPullBack,
  roomId,
  messageDecorators,
  kernel,
}: BubbleProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const warmLook = useWarmChat();
  const outer = radius.bubble;
  const words = text.trim() !== "";
  const incidentBlock = useMemo(() => getIncidentReportBlock(blocks), [blocks]);
  const incidentRenderer = getMobileMessageBlockRenderer("incident_report");
  const opsReceipt = useMemo(() => getOpsReportReceiptBlock(blocks), [blocks]);
  const quoteItems = useMemo(() => messageQuotesOf({ reply, quotes }), [reply, quotes]);
  const hasQuotes = quoteItems.length > 0;
  const cacheKey = buildMarkdownCacheKey(messageId, updatedAt ?? at);
  const parsedBlocks = useMemo(() => (words ? getCachedBlocks(text, cacheKey, { breaks: true }) : EMPTY_BLOCKS), [words, text, cacheKey]);
  const rich = useMemo(() => parsedBlocks.some((block) => block.kind !== "para"), [parsedBlocks]);
  const attachmentOnly = !words && !hasQuotes && !incidentBlock && files && files.length > 0;
  const decoratorContext = useMemo<MobileMessageDecoratorContext>(
    () => ({ roomId, messageId, text, mine: true, at, blocks, onLink, onOpenThread }),
    [roomId, messageId, text, at, blocks, onLink, onOpenThread],
  );
  const messageActionContext = useMemo(() => ({ roomId, messageId, text, mine: true, at, blocks }), [roomId, messageId, text, at, blocks]);
  return (
    <View
      style={[
        styles.mine,
        warmLook && styles.mineWarm,
        incidentBlock && styles.mineIncident,
        (rich || quoteItems.length > 1) && !incidentBlock && (warmLook ? styles.mineWideWarm : styles.mineWide),
        highlighted && { backgroundColor: colors.accentSoft, borderRadius: outer, padding: 4 },
        { gap: spacing.xs },
      ]}
    >
      {pinned && <PinBadge />}
      {files &&
        files.length > 0 &&
        (attachmentOnly && onMenu ? (
          <Pressable onLongPress={onMenu} delayLongPress={350} accessibilityHint="Long press to pin, reply or copy">
            <Attachments files={files} align="right" />
          </Pressable>
        ) : (
          <Attachments files={files} align="right" />
        ))}
      {incidentBlock && incidentRenderer ? (
        incidentRenderer({
          block: { kind: "incident_report", payload: incidentBlock },
          index: 0,
          messageId,
          onJumpToRoomMessage,
          onReportAgainFromCard,
        })
      ) : words || hasQuotes ? (
        <Pressable
          onLongPress={onMenu}
          delayLongPress={350}
          accessibilityHint={onMenu ? "Long press to pin, reply or copy" : undefined}
          testID="user-bubble"
          style={[warmLook ? warmUserBubble(warm.userBubble) : userBubbleSurface(colors, radius), { gap: spacing.sm }]}
        >
          {hasQuotes && <BubbleQuotesStrip quotes={quoteItems} onBubble onQuote={onQuote} />}
          {words && (
            <Markdown
              text={text}
              blocks={parsedBlocks}
              variant="chat"
              color={colors.onBubbleMine}
              breaks
              taskRefs
              mentions={mentions}
              onMentionPress={onMentionPress}
              onUserBubble
              onLink={onLink}
              image={inlineImage}
            />
          )}
        </Pressable>
      ) : null}
      {(localOpsReport || opsReceipt) && (
        <OpsReportReceiptPill
          receipt={opsReceipt}
          localEntry={localOpsReport}
          serverUnreachable={serverUnreachable}
          align="right"
          onPress={onJumpToRoomMessage}
          onOpenReview={onOpenOpsReview}
          onRetryLocal={onRetryOpsReport}
        />
      )}
      {threads && threads.length > 0 && onOpenThread
        ? threads.map((t) => <AnchorThreadLine key={t.room} thread={t} align="right" onOpen={onOpenThread} />)
        : null}
      <MessageDecoratorFooters context={decoratorContext} messageDecorators={messageDecorators} kernel={kernel} />
      <PluginSlot slot="chat_message_action" kernel={kernel} context={messageActionContext} inline bare />
      {onPullBack ? <PullBackAction messageId={messageId} allMessages={allMessages} onPullBack={onPullBack} /> : null}
    </View>
  );
});

export interface AssistantBubbleProps extends BubbleProps {
  trace?: TraceSummary | null;
  refs?: readonly MessageRef[] | null;
  rollup?: RollupMeta | null;
  taskStatus: (id: number) => TaskStatus | undefined;
  /** How long the agent worked on this reply, for the "Worked for" recap, when known. */
  workedMs?: number | null;
  /** Who answered (the ember by its name, or the room's agent) and when: the quiet landmark that starts the turn. */
  author?: string;
  authorAgentId?: string | null;
  authorRole?: CastRole;
  showAuthorHeader?: boolean;
  blocks?: readonly MessageBlock[] | null;
  agents?: readonly AgentRow[];
  onCancelDelegation?: (parentThreadId: number) => void | Promise<void>;
  onPickDecision?: (block: DecisionCardBlock, choice: string) => Promise<void> | void;
  onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
  onPickIssueDecision?: (taskId: number, threadRoom: number | null, choice: string) => void;
  onResolveDuplicate?: (messageId: number, action: "merge" | "create_new") => void;
  /** Optional memory attributions rendered as a subtle `"Remembered from <label>"` line beneath the reply. */
  recalledFrom?: readonly MemoryAttributionItem[] | null;
  onPressMemoryAttribution?: (items: readonly MemoryAttributionItem[]) => void;
  onActionPrompt?: (block: ActionPromptBlockData, actionId: string, label: string, messageId?: number) => Promise<void> | void;
  onConnectHatchedBot?: (block: BotHatchedBlockData) => void;
  onOpenHatchedBotChat?: (block: BotHatchedBlockData) => void;
  onDismissHatchedBot?: (block: BotHatchedBlockData) => void;
  /** Who `@mention`ed the Agent this reply answers ("you"), for its `replying to @…` line. */
  replyingTo?: string | null;
  /** True right after this reply finishes handing off so the character settles with happy `^ ^` eyes. */
  justArrived?: boolean;
}

/** "09:42": the clock time of an instant, or null when it has none. */
function clockOf(at: string | null | undefined): string | null {
  if (!at) return null;
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return null;
  return date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

/**
 * OpenSecond's answer: rendered as an open editorial canvas or a subtle framed bubble depending on the active chat
 * layout choice, with trace and ref chips beneath it. Its height is its words' own: nothing sizes it but its content.
 */
export const AssistantBubble = memo(function AssistantBubble({
  messageId,
  at,
  updatedAt,
  text,
  files,
  reply,
  quotes,
  trace,
  refs,
  rollup,
  threads,
  onOpenThread,
  onLink,
  onMenu,
  onQuote,
  taskStatus,
  pinned,
  highlighted,
  mentions,
  onMentionPress,
  workedMs,
  author,
  authorAgentId,
  authorRole,
  showAuthorHeader,
  blocks,
  agents,
  onCancelDelegation,
  onPickDecision,
  localOpsReport,
  serverUnreachable,
  onJumpToRoomMessage,
  onOpenOpsReview,
  onRetryOpsReport,
  onReportAgainFromCard,
  onOpenIssueThread,
  onPickIssueDecision,
  onResolveDuplicate,
  recalledFrom,
  onPressMemoryAttribution,
  onActionPrompt,
  onConnectHatchedBot,
  onOpenHatchedBotChat,
  onDismissHatchedBot,
  replyingTo,
  justArrived = false,
  roomId,
  messageDecorators,
  kernel,
}: AssistantBubbleProps) {
  const theme = useTheme();
  const { colors, radius, spacing, scheme } = theme;
  const [happy, setHappy] = useState(Boolean(justArrived));
  const [prevJustArrived, setPrevJustArrived] = useState(Boolean(justArrived));
  if (Boolean(justArrived) !== prevJustArrived) {
    setPrevJustArrived(Boolean(justArrived));
    setHappy(Boolean(justArrived));
  }
  useEffect(() => {
    if (!justArrived) return undefined;
    const timer = setTimeout(() => setHappy(false), 1200);
    return () => clearTimeout(timer);
  }, [justArrived]);
  const words = text.trim() !== "";
  const quoteItems = useMemo(() => messageQuotesOf({ reply, quotes }), [reply, quotes]);
  const cacheKey = buildMarkdownCacheKey(messageId, updatedAt ?? at);
  const parsedBlocks = useMemo(() => (words ? getCachedBlocks(text, cacheKey, { split: true }) : EMPTY_BLOCKS), [words, text, cacheKey]);
  const decisionBlocks = useMemo(
    () => (blocks ?? []).filter((b): b is Extract<MessageBlock, { kind: "decision" }> => b.kind === "decision"),
    [blocks],
  );
  const incidentBlock = useMemo(() => getIncidentReportBlock(blocks), [blocks]);
  const incidentRenderer = getMobileMessageBlockRenderer("incident_report");
  const opsReceipt = useMemo(() => getOpsReportReceiptBlock(blocks), [blocks]);
  const memoryAttributions = useMemo(() => parseMemoryAttributions(recalledFrom), [recalledFrom]);
  const hasIssueBlocks = useMemo(
    () =>
      (blocks ?? []).some(
        (b) =>
          (b.kind === "issue_card" || b.kind === "issue_list" || b.kind === "issue_duplicate") &&
          Boolean(getMobileMessageBlockRenderer(b.kind) ?? resolveMobileKernelMessageBlockRenderer(b.kind)),
      ),
    [blocks],
  );
  const rich = useMemo(
    () => parsedBlocks.some((block) => block.kind !== "para") || decisionBlocks.length > 0 || hasIssueBlocks,
    [parsedBlocks, decisionBlocks.length, hasIssueBlocks],
  );
  const hasTrace = messageId !== undefined && trace !== null && trace !== undefined && trace.steps > 0;
  const foldedWorkSummary = useMemo(
    () =>
      hasTrace
        ? formatFoldedWorkSummary({
            durationMs: workedMs,
            steps: trace.steps,
            files: trace.files,
            added: trace.added,
            removed: trace.removed,
            commands: trace.commands,
          })
        : null,
    [hasTrace, workedMs, trace],
  );
  const attachmentOnly = !words && quoteItems.length === 0 && files && files.length > 0;
  const warmLook = useWarmChat();
  const surface = warmLook ? warmAssistantSurface(chatInk(theme), rich || hasTrace) : assistantSurfaceStyle(theme, rich || hasTrace);
  const { outer } = bubbleRadii(radius);
  const showHead = Boolean(author) && (showAuthorHeader ?? (!warmLook || Boolean(replyingTo)));
  const decoratorContext = useMemo<MobileMessageDecoratorContext>(
    () => ({ roomId, messageId, text, mine: false, at, blocks, onLink, onOpenThread }),
    [roomId, messageId, text, at, blocks, onLink, onOpenThread],
  );
  const messageActionContext = useMemo(() => ({ roomId, messageId, text, mine: false, at, blocks }), [roomId, messageId, text, at, blocks]);
  if (rollup) {
    return (
      <ThreadUpdateRow
        message={{
          id: messageId ?? 0,
          mine: false,
          event: true,
          text,
          time: clockOf(at) ?? "",
          at: (at ?? "") as string,
          files: files ? [...files] : undefined,
          refs: refs ? [...refs] : undefined,
          rollup,
          threads: threads ? [...threads] : undefined,
          blocks: blocks ? [...blocks] : undefined,
          authorAgentId,
        }}
        agents={agents}
        mentions={mentions}
        onMentionPress={onMentionPress}
        onLink={onLink}
        onOpenThread={onOpenThread}
        onOpenIssueThread={onOpenIssueThread}
        onPickDecision={onPickDecision}
      />
    );
  }
  return (
    <View
      testID={authorAgentId ? `assistant-msg-${authorAgentId}` : undefined}
      style={[
        surface.container,
        highlighted && { backgroundColor: colors.accentSoft, borderRadius: outer, padding: 4 },
        { gap: spacing.sm },
      ]}
    >
      {/* The warm frames start a 1:1 reply quietly; multi-agent channels always attribute the speaking teammate. */}
      {showHead ? (
        <View testID="assistant-turn-head" style={styles.turnHead}>
          {authorRole ? (
            <View style={[styles.agentBadgeTile, { backgroundColor: avatarTileBg(authorRole, scheme) }]}>
              <TeammateAvatar
                role={authorRole}
                name={author ?? ""}
                lead={authorAgentId === "main"}
                size={14}
                state={happy ? "happy" : "idle"}
              />
            </View>
          ) : (
            <Face size={16} />
          )}
          <Text variant="caption" weight="600">
            {author}
          </Text>
          {replyingTo ? (
            <Text variant="caption" tone="tertiary" numberOfLines={1}>
              {`replying to @${replyingTo}`}
            </Text>
          ) : null}
          {clockOf(at) ? (
            <Text variant="caption" tone="tertiary" style={styles.tabular}>
              {clockOf(at)}
            </Text>
          ) : null}
        </View>
      ) : null}
      {pinned && <PinBadge />}
      {files &&
        files.length > 0 &&
        (attachmentOnly && onMenu ? (
          <Pressable onLongPress={onMenu} delayLongPress={350} accessibilityHint="Long press to pin, reply or copy">
            <Attachments files={files} />
          </Pressable>
        ) : (
          <Attachments files={files} />
        ))}
      {quoteItems.length > 0 && <BubbleQuotesStrip quotes={quoteItems} onBubble={false} onQuote={onQuote} />}
      {(words || decisionBlocks.length > 0) && (
        <Pressable
          testID="assistant-bubble"
          onLongPress={onMenu}
          delayLongPress={350}
          accessibilityHint={onMenu ? "Long press to pin, reply or copy" : undefined}
          style={surface.surface}
        >
          {words ? (
            <Markdown
              text={text}
              blocks={parsedBlocks}
              variant="chat"
              split
              taskRefs
              mentions={mentions}
              onMentionPress={onMentionPress}
              onLink={onLink}
              image={inlineImage}
            />
          ) : null}
          {decisionBlocks.map((block, idx) => {
            const payload = block.payload as DecisionCardBlock;
            const liveTaskStatus = payload.taskId != null ? taskStatus(payload.taskId) : undefined;
            const resolvedFallback = payload.state == null && liveTaskStatus != null && liveTaskStatus !== "waiting";
            return (
              <InlineDecisionCard
                key={`${block.kind}-${payload.askId ?? idx}`}
                block={payload}
                messageText={text}
                resolvedFallback={resolvedFallback}
                onPick={onPickDecision}
              />
            );
          })}
        </Pressable>
      )}
      {hasTrace ? (
        <View style={styles.traceGroup}>
          {foldedWorkSummary ? (
            <Text testID="mobile-folded-work-summary" variant="caption" tone="tertiary" numberOfLines={1}>
              {foldedWorkSummary}
            </Text>
          ) : null}
          <TraceRow messageId={messageId} summary={trace} workedMs={workedMs} />
        </View>
      ) : null}
      {incidentBlock && incidentRenderer
        ? incidentRenderer({
            block: { kind: "incident_report", payload: incidentBlock },
            index: 0,
            messageId,
            onJumpToRoomMessage,
            onReportAgainFromCard,
          })
        : null}
      {blocks && blocks.length > 0
        ? blocks.map((block, idx) => {
            if (block.kind === "incident_report") return null;
            const ctx: MobileMessageBlockRendererContext = {
              block,
              index: idx,
              messageId,
              agents,
              onOpenThread,
              onCancelDelegation,
              onOpenIssueThread,
              onPickIssueDecision,
              onResolveDuplicate,
              onJumpToRoomMessage,
              onReportAgainFromCard,
            };
            const registered = getMobileMessageBlockRenderer(block.kind);
            if (registered) {
              return registered(ctx);
            }
            const kernelRenderer = resolveMobileKernelMessageBlockRenderer(block.kind);
            if (kernelRenderer) {
              try {
                const rendered = kernelRenderer(block, ctx);
                if (!isRenderableReactNode(rendered)) return null;
                return (
                  <PluginErrorBoundary
                    key={`${block.kind}-${idx}`}
                    pluginId={block.kind}
                    pluginName={block.kind}
                    slotId={`message-block-${idx}`}
                  >
                    {rendered}
                  </PluginErrorBoundary>
                );
              } catch {
                return null;
              }
            }
            if (block.kind === "delegation_group") {
              return (
                <DelegationGroupCard
                  key={`${block.kind}-${idx}`}
                  block={block.payload as DelegationGroupBlock}
                  agents={agents}
                  onOpenThread={onOpenThread}
                  onCancelGroup={onCancelDelegation}
                />
              );
            }
            const blockKind: string = block.kind;
            if (blockKind === "action_prompt") {
              const parsed = parseActionPromptBlock(block);
              return parsed ? (
                <ActionPromptBlockView key={`${blockKind}-${idx}`} block={parsed} messageId={messageId} onAction={onActionPrompt} />
              ) : null;
            }
            if (blockKind === "spawned_thread") {
              const parsed = parseSpawnedThreadBlock(block);
              return parsed ? (
                <SpawnedThreadBlockView key={`${blockKind}-${parsed.threadId}-${idx}`} block={parsed} onOpenThread={onOpenThread} />
              ) : null;
            }
            if (blockKind === "bot_hatched") {
              const parsed = parseBotHatchedBlock(block);
              return parsed ? (
                <BotHatchedBlockView
                  key={`${blockKind}-${parsed.agentId}-${idx}`}
                  block={parsed}
                  onConnect={onConnectHatchedBot}
                  onOpenChat={onOpenHatchedBotChat}
                  onLater={onDismissHatchedBot}
                />
              ) : null;
            }
            return null;
          })
        : null}
      {localOpsReport || opsReceipt ? (
        <OpsReportReceiptPill
          receipt={opsReceipt}
          localEntry={localOpsReport}
          serverUnreachable={serverUnreachable}
          align="left"
          onPress={onJumpToRoomMessage}
          onOpenReview={onOpenOpsReview}
          onRetryLocal={onRetryOpsReport}
        />
      ) : null}
      {refs && refs.length > 0 && <RefChips refs={refs} taskStatus={taskStatus} />}
      {memoryAttributions.length > 0 ? <MemoryAttributionLine items={memoryAttributions} onPress={onPressMemoryAttribution} /> : null}
      {threads && threads.length > 0 && onOpenThread
        ? threads.map((t) => <AnchorThreadLine key={t.room} thread={t} align="left" onOpen={onOpenThread} />)
        : null}
      <MessageDecoratorFooters context={decoratorContext} messageDecorators={messageDecorators} kernel={kernel} />
      <PluginSlot slot="chat_message_action" kernel={kernel} context={messageActionContext} inline bare />
    </View>
  );
});

/** "Today 09:41", "Yesterday 18:02", "Monday 08:15", "Thu 2 Oct 19:30": small and centered over a row. */
export function Stamp({ date, now = new Date() }: { date: Date; now?: Date }) {
  const time = date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  const day = dayWord(date, now);
  return (
    <Text variant="caption" tone="secondary" align="center" style={styles.stamp}>
      <Text variant="caption" tone="secondary" weight="600">
        {day}
      </Text>{" "}
      {time}
    </Text>
  );
}

function dayWord(date: Date, now: Date): string {
  const start = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((start(now) - start(date)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  if (days < 6) return date.toLocaleDateString("en-GB", { weekday: "long" });
  return date.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
}

const styles = StyleSheet.create({
  turnHead: { flexDirection: "row", alignItems: "center", gap: 6 },
  agentBadgeTile: { width: 18, height: 18, borderRadius: 6, alignItems: "center", justifyContent: "center" },
  tabular: { fontVariant: ["tabular-nums"] },
  mine: { alignSelf: "flex-end", alignItems: "flex-end", maxWidth: "70%" },
  // A bubble holding a list, a quote or code gets the full 70%: sized to its words, its rows would be measured at one
  // width and drawn at another, and lines would spill out of it.
  mineWide: { width: "70%", alignItems: "stretch" },
  mineWarm: { maxWidth: "80%" },
  mineWideWarm: { width: "80%", alignItems: "stretch" },
  mineIncident: { width: "100%", maxWidth: "100%", alignItems: "stretch" },
  stamp: { paddingTop: 10, paddingBottom: 2 },
  inlineImageFrame: { width: 240, height: 180, borderRadius: 12, overflow: "hidden", position: "relative" },
  inlineImage: { width: 240, height: 180, borderRadius: 12 },
  inlineImageVeil: { position: "absolute", top: 0, right: 0, bottom: 0, left: 0, opacity: 0.2 },
  traceGroup: { gap: 2 },
  pinBadge: { flexDirection: "row", alignItems: "center", gap: 4 },
  singleQuote: { alignSelf: "flex-start" },
});
