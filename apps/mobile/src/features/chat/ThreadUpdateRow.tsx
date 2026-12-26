import { useNavigation } from "@react-navigation/native";
import * as Haptics from "expo-haptics";
import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Svg, { Circle, Path } from "react-native-svg";
import type { AgentRow, ChatMsg, DecisionCardBlock, Issue, RoomRow } from "@/api";
import { avatarTileBg } from "@/features/agents/spaceTeammates";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Markdown, TeammateAvatar, Text, type MentionMeta } from "@/ui";
import { chatInk } from "./chatCard";
import { assistantSurfaceStyle, warmAssistantSurface } from "./chatSurface";
import { resolveThreadUpdate, type ThreadUpdateAttachment, type ThreadUpdateKind } from "./threadUpdates";
import { useWarmChat } from "./warmChat";

interface ThreadPalette {
  ok: string;
  bad: string;
  faint: string;
  needBg: string;
  needBorder: string;
  sunInk: string;
  sunFill: string;
  sunText: string;
  sunDetail: string;
  bg: string;
}

function useThreadPalette(): ThreadPalette {
  const { scheme, colors, warm } = useTheme();
  const dark = scheme === "dark";
  return {
    ok: dark ? "#5FC48D" : "#2B8A59",
    bad: dark ? "#F47F6E" : "#C4382A",
    faint: colors.textTertiary,
    needBg: dark ? "#231B0E" : "#FFF6E4",
    needBorder: dark ? "rgba(255, 184, 77, 0.36)" : "rgba(224, 148, 30, 0.45)",
    sunInk: dark ? "#FFC872" : "#8A5200",
    sunFill: warm.sun,
    sunText: warm.sunInk,
    sunDetail: "#4B3812",
    bg: colors.background,
  };
}

/** Three status marks only: finished (check), stuck (!), stopped (slash). Questions use the amber card; answers need no mark. */
export function ThreadStatusGlyph({ kind }: { kind: "done" | "stuck" | "stopped" }) {
  const p = useThreadPalette();
  return (
    <Svg width={16} height={16} viewBox="0 0 16 16" fill="none" accessible={false} style={styles.glyph}>
      {kind === "done" ? (
        <>
          <Circle cx="8" cy="8" r="7.5" fill={p.ok} />
          <Path d="M4.8 8.3L7 10.5L11.3 5.8" stroke={p.bg} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : kind === "stuck" ? (
        <>
          <Circle cx="8" cy="8" r="7.5" fill={p.bad} />
          <Path d="M8 4.3V8.7" stroke={p.bg} strokeWidth={1.9} strokeLinecap="round" />
          <Circle cx="8" cy="11.5" r="1" fill={p.bg} />
        </>
      ) : (
        <>
          <Circle cx="8" cy="8" r="6.7" stroke={p.faint} strokeWidth={1.6} />
          <Path d="M3.5 12.5L12.5 3.5" stroke={p.faint} strokeWidth={1.6} />
        </>
      )}
    </Svg>
  );
}

function glyphKindFor(kind: ThreadUpdateKind): "done" | "stuck" | "stopped" | null {
  if (kind === "done") return "done";
  if (kind === "stuck") return "stuck";
  if (kind === "stopped") return "stopped";
  return null;
}

export interface ThreadUpdateRowProps {
  message: ChatMsg;
  issues?: readonly Issue[];
  agents?: readonly AgentRow[];
  rooms?: readonly RoomRow[];
  isDirectDm?: boolean;
  dmAgentId?: string | null;
  isLatestAskForThread?: boolean;
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  onLink: (url: string) => void;
  onOpenThread?: (room: number) => void;
  onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
  onPickDecision?: (block: DecisionCardBlock, choice: string) => Promise<void> | void;
}

interface AnswerState {
  msgId: number;
  optimisticChoice: string | null;
  submitting: string | null;
  sendError: string | null;
}

function AttachmentButton({ item, onLink, testID }: { item: ThreadUpdateAttachment; onLink: (url: string) => void; testID?: string }) {
  const navigation = useNavigation();
  const theme = useTheme();
  const ink = chatInk(theme);
  const handlePress = () => {
    if (!item.url) return;
    if (/^(?:https?|opensecond):\/\//i.test(item.url)) {
      onLink(item.url);
      return;
    }
    navigation.navigate("File", {
      path: item.url,
      name: item.name,
      kind: item.file?.kind ?? item.fileKind ?? "file",
    });
  };
  return (
    <Pressable
      testID={testID}
      onPress={handlePress}
      disabled={!item.url}
      accessibilityRole={item.kind === "link" ? "link" : "button"}
      accessibilityLabel={item.name}
      style={({ pressed }) => [styles.att, { borderColor: ink.line2 }, pressed && styles.rowPressed]}
    >
      <Icon name={item.kind === "link" ? "link-outline" : "document-outline"} size={17} color={theme.colors.text} />
      <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.attText, { color: theme.colors.text }]}>
        {item.name}
      </Text>
    </Pressable>
  );
}

/**
 * Single calm row or single amber question card for a parent-chat thread update on iPhone.
 * Replaces the legacy pill + bubble + branch chip triple render.
 */
export function ThreadUpdateRow({
  message,
  issues,
  agents,
  rooms,
  isDirectDm = false,
  dmAgentId = null,
  isLatestAskForThread = true,
  mentions,
  onMentionPress,
  onLink,
  onOpenThread,
  onOpenIssueThread,
  onPickDecision,
}: ThreadUpdateRowProps) {
  const theme = useTheme();
  const { colors } = theme;
  const ink = chatInk(theme);
  const p = useThreadPalette();
  const warmLook = useWarmChat();
  const [answerState, setAnswerState] = useState<AnswerState | null>(null);
  const currentAnswer = answerState?.msgId === message.id ? answerState : null;
  const optimisticChoice = currentAnswer?.optimisticChoice ?? null;
  const submitting = currentAnswer?.submitting ?? null;
  const sendError = currentAnswer?.sendError ?? null;

  const model = resolveThreadUpdate({ message, issues, agents, rooms, isDirectDm, dmAgentId, isLatestAskForThread });
  const canOpen = model.threadRoomId != null || model.taskId != null;

  const openThread = () => {
    if (model.threadRoomId != null && onOpenThread) {
      onOpenThread(model.threadRoomId);
      return;
    }
    if (model.taskId != null && onOpenIssueThread) {
      onOpenIssueThread(model.taskId, model.taskKey ?? String(model.taskId), model.threadRoomId);
    }
  };

  const handleAnswer = (choiceValue: string, displayLabel: string) => {
    if (submitting !== null) return;
    const targetMsgId = message.id;
    setAnswerState({ msgId: targetMsgId, optimisticChoice: displayLabel, submitting: choiceValue, sendError: null });
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "ThreadUpdateRow: haptics");
    const block: DecisionCardBlock = {
      question: model.question ?? model.title,
      options: model.options.map((o) => o.choiceValue),
      taskId: model.taskId,
      threadId: model.threadRoomId,
    };
    const task = onPickDecision
      ? Promise.resolve().then(() => onPickDecision(block, choiceValue))
      : Promise.reject(new Error("Could not send. Try again"));
    task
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
  const showFace = !model.hideAgent && model.agentRole !== null;
  const indent = showFace ? 30 : 0;

  if (effectiveChosen) {
    return (
      <Pressable
        testID={`thread-update-row-${message.id}`}
        onPress={openThread}
        disabled={!canOpen}
        accessibilityRole="button"
        accessibilityLabel={`You chose ${effectiveChosen}: ${model.title}. Opens the thread`}
        style={({ pressed }) => [styles.row, pressed && canOpen && styles.rowPressed]}
      >
        {showFace && model.agentRole ? (
          <TeammateAvatar role={model.agentRole} name={model.agentName ?? ""} size={22} frame="native" />
        ) : null}
        <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.rowText, { color: colors.textSecondary }]}>
          {"You chose "}
          <Text style={[styles.rowBold, { color: colors.text }]}>{effectiveChosen}</Text>
          {` for ${model.title}`}
        </Text>
      </Pressable>
    );
  }

  if (model.kind === "ask") {
    const hasButtons = model.options.length > 0;
    const questionText = model.question ?? model.title;
    return (
      <View
        testID={`thread-update-card-${message.id}`}
        accessibilityLabel={questionText}
        style={[styles.askCard, { backgroundColor: p.needBg, borderColor: p.needBorder }]}
      >
        <Pressable
          testID={`thread-update-card-header-${message.id}`}
          onPress={openThread}
          disabled={!canOpen}
          accessibilityRole="button"
          accessibilityLabel={
            showFace && model.agentName
              ? `${model.agentName} asks about ${model.title}. Opens the thread`
              : `${model.title}. Opens the thread`
          }
          style={({ pressed }) => [styles.askHeader, pressed && canOpen && styles.rowPressed]}
        >
          {showFace && model.agentRole ? (
            <>
              <TeammateAvatar role={model.agentRole} name={model.agentName ?? ""} size={22} frame="native" />
              <Text style={[styles.askWho, { color: p.sunInk }]}>{`${model.agentName} asks`}</Text>
            </>
          ) : null}
          <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.askTitle, { color: colors.textSecondary }]}>
            {model.title}
          </Text>
          <Icon name="chevron-forward" size={15} color={colors.textSecondary} />
        </Pressable>

        {hasButtons ? (
          <View>
            <Text style={[styles.askQuestion, { color: colors.text }]}>{questionText}</Text>
            {model.why ? <Text style={[styles.askWhy, { color: colors.textSecondary }]}>{model.why}</Text> : null}
          </View>
        ) : (
          <Pressable
            onPress={openThread}
            disabled={!canOpen}
            accessibilityRole="button"
            accessibilityLabel={`${questionText}. Opens the thread`}
            style={({ pressed }) => [pressed && canOpen && styles.rowPressed]}
          >
            <Text style={[styles.askQuestion, { color: colors.text }]}>{questionText}</Text>
            {model.why ? <Text style={[styles.askWhy, { color: colors.textSecondary }]}>{model.why}</Text> : null}
          </Pressable>
        )}

        {hasButtons ? (
          <View style={styles.opts}>
            {model.options.map((opt, idx) => {
              const filled = opt.recommended;
              return (
                <Pressable
                  key={`${opt.choiceValue}-${idx}`}
                  testID={`thread-update-option-${message.id}-${idx}`}
                  disabled={submitting !== null}
                  onPress={() => handleAnswer(opt.choiceValue, opt.label)}
                  accessibilityRole="button"
                  accessibilityLabel={opt.detail ? `${opt.label}, ${opt.detail}` : opt.label}
                  style={({ pressed }) => [
                    styles.opt,
                    filled
                      ? { backgroundColor: p.sunFill, borderColor: "transparent" }
                      : { backgroundColor: "transparent", borderColor: ink.line2 },
                    pressed && styles.optPressed,
                  ]}
                >
                  <Text style={[styles.optLabel, { color: filled ? p.sunText : colors.text }]}>{opt.label}</Text>
                  {opt.detail ? (
                    <Text numberOfLines={1} style={[styles.optDetail, { color: filled ? p.sunDetail : colors.textSecondary }]}>
                      {opt.detail}
                    </Text>
                  ) : null}
                </Pressable>
              );
            })}
          </View>
        ) : null}

        {sendError ? (
          <Text testID={`thread-update-error-${message.id}`} style={[styles.errorText, { color: colors.danger }]}>
            {sendError}
          </Text>
        ) : null}
      </View>
    );
  }

  const glyph = glyphKindFor(model.kind);
  const surface = warmLook ? warmAssistantSurface(ink, false) : assistantSurfaceStyle(theme, false);

  return (
    <View style={styles.stackRoot}>
      <Pressable
        testID={`thread-update-row-${message.id}`}
        onPress={openThread}
        disabled={!canOpen}
        accessibilityRole="button"
        accessibilityLabel={`${model.lead}: ${model.title}. Opens the thread`}
        style={({ pressed }) => [styles.row, pressed && canOpen && styles.rowPressed]}
      >
        {showFace && model.agentRole ? (
          <TeammateAvatar role={model.agentRole} name={model.agentName ?? ""} size={22} frame="native" />
        ) : null}
        <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.rowText, { color: colors.textSecondary }]}>
          {`${model.lead} `}
          <Text style={[styles.rowBold, { color: colors.text }]}>{model.title}</Text>
        </Text>
        {glyph ? <ThreadStatusGlyph kind={glyph} /> : null}
      </Pressable>

      {model.kind === "stuck" && model.reason ? (
        <Text testID={`thread-update-reason-${message.id}`} style={[styles.why, { paddingLeft: indent, color: colors.textSecondary }]}>
          {model.reason}
        </Text>
      ) : null}

      {model.realWords ? (
        <View testID={`thread-update-result-${message.id}`} style={[surface.surface, styles.resultBubble]}>
          <Markdown
            text={model.realWords}
            variant="chat"
            split
            taskRefs
            mentions={mentions}
            onMentionPress={onMentionPress}
            onLink={onLink}
          />
          {model.attachments.length > 0 ? (
            <View style={styles.resultAttachments}>
              {model.attachments.map((att, idx) => (
                <AttachmentButton key={`${att.url}-${idx}`} testID={`thread-update-att-${message.id}-${idx}`} item={att} onLink={onLink} />
              ))}
            </View>
          ) : null}
        </View>
      ) : model.attachments.length > 0 ? (
        <View style={[styles.indentedAttachments, { paddingLeft: indent }]}>
          {model.attachments.map((att, idx) => (
            <AttachmentButton key={`${att.url}-${idx}`} testID={`thread-update-att-${message.id}-${idx}`} item={att} onLink={onLink} />
          ))}
        </View>
      ) : null}
    </View>
  );
}

export interface ThreadUpdateFoldProps {
  id: string;
  msgs: readonly ChatMsg[];
  issues?: readonly Issue[];
  agents?: readonly AgentRow[];
  rooms?: readonly RoomRow[];
  isDirectDm?: boolean;
  dmAgentId?: string | null;
  onOpenThread?: (room: number) => void;
  onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
}

/** Three or more bare finished thread updates folded into one expandable calm row. */
export function ThreadUpdateFold({
  id,
  msgs,
  issues,
  agents,
  rooms,
  isDirectDm = false,
  dmAgentId = null,
  onOpenThread,
  onOpenIssueThread,
}: ThreadUpdateFoldProps) {
  const { colors, scheme } = useTheme();
  const [openForId, setOpenForId] = useState<string | null>(null);
  const open = openForId === id;

  const items = msgs.map((message) => ({
    message,
    model: resolveThreadUpdate({ message, issues, agents, rooms, isDirectDm, dmAgentId }),
  }));
  const faces = items.filter((item) => !item.model.hideAgent && item.model.agentRole !== null).slice(0, 3);

  return (
    <View testID={`thread-update-fold-${id}`}>
      <Pressable
        testID={`thread-update-fold-toggle-${id}`}
        onPress={() => setOpenForId((cur) => (cur === id ? null : id))}
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={`${msgs.length} finished. Shows them`}
        style={({ pressed }) => [styles.row, pressed && styles.rowPressed]}
      >
        {faces.length > 0 ? (
          <View style={styles.faceStack}>
            {faces.map((item, idx) => (
              <View
                key={item.message.id}
                style={[
                  idx > 0 && styles.faceOverlap,
                  item.model.agentRole ? { backgroundColor: avatarTileBg(item.model.agentRole, scheme), borderRadius: 11 } : undefined,
                ]}
              >
                <TeammateAvatar role={item.model.agentRole!} name={item.model.agentName ?? ""} size={22} frame="native" />
              </View>
            ))}
          </View>
        ) : null}
        <Text numberOfLines={1} style={[styles.rowText, styles.rowBold, { color: colors.text }]}>
          {`${msgs.length} finished`}
        </Text>
        <ThreadStatusGlyph kind="done" />
        <Icon name={open ? "chevron-up" : "chevron-down"} size={16} color={colors.textSecondary} />
      </Pressable>

      {open ? (
        <View testID={`thread-update-fold-list-${id}`}>
          {items.map(({ message, model }) => {
            const showFace = !model.hideAgent && model.agentRole !== null;
            const canOpen = model.threadRoomId != null || model.taskId != null;
            const label =
              showFace && model.agentName ? `${model.agentName}: ${model.title}. Opens the thread` : `${model.title}. Opens the thread`;
            return (
              <Pressable
                key={message.id}
                testID={`thread-update-fold-item-${message.id}`}
                onPress={() => {
                  if (model.threadRoomId != null && onOpenThread) {
                    onOpenThread(model.threadRoomId);
                  } else if (model.taskId != null && onOpenIssueThread) {
                    onOpenIssueThread(model.taskId, model.taskKey ?? String(model.taskId), model.threadRoomId);
                  }
                }}
                disabled={!canOpen}
                accessibilityRole="button"
                accessibilityLabel={label}
                style={({ pressed }) => [styles.row, styles.foldItemRow, pressed && canOpen && styles.rowPressed]}
              >
                {showFace && model.agentRole ? (
                  <TeammateAvatar role={model.agentRole} name={model.agentName ?? ""} size={22} frame="native" />
                ) : null}
                <Text numberOfLines={1} ellipsizeMode="tail" style={[styles.rowText, { color: colors.textSecondary }]}>
                  {showFace && model.agentName ? `${model.agentName} ` : ""}
                  <Text style={[styles.rowBold, { color: colors.text }]}>{model.title}</Text>
                </Text>
              </Pressable>
            );
          })}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  stackRoot: { gap: 4 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    minHeight: 44,
    width: "100%",
  },
  foldItemRow: { marginVertical: -2 },
  rowPressed: { opacity: 0.55 },
  rowText: {
    flexShrink: 1,
    fontSize: 14,
    lineHeight: 20,
    letterSpacing: -0.15,
  },
  rowBold: {
    fontWeight: "600",
    letterSpacing: -0.25,
  },
  glyph: { flexShrink: 0 },
  why: {
    marginTop: -6,
    fontSize: 13.5,
    lineHeight: 19,
  },
  indentedAttachments: {
    flexDirection: "row",
    flexWrap: "wrap",
    gap: 8,
    marginTop: -2,
  },
  resultBubble: {
    marginTop: 2,
  },
  resultAttachments: {
    marginTop: 9,
    gap: 8,
  },
  att: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    minHeight: 44,
    borderRadius: 12,
    borderWidth: 1,
    paddingHorizontal: 13,
    maxWidth: "100%",
  },
  attText: {
    flexShrink: 1,
    fontSize: 13.5,
    lineHeight: 18,
    fontWeight: "600",
  },
  askCard: {
    borderWidth: 1,
    borderRadius: 18,
    paddingTop: 4,
    paddingHorizontal: 14,
    paddingBottom: 14,
  },
  askHeader: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    minHeight: 44,
  },
  askWho: {
    fontSize: 14,
    lineHeight: 20,
    fontWeight: "600",
  },
  askTitle: {
    flex: 1,
    minWidth: 0,
    fontSize: 14,
    lineHeight: 20,
  },
  askQuestion: {
    marginTop: 1,
    fontSize: 17,
    lineHeight: 22,
    fontWeight: "600",
    letterSpacing: -0.35,
  },
  askWhy: {
    marginTop: 4,
    fontSize: 14.5,
    lineHeight: 21,
  },
  opts: {
    marginTop: 13,
    gap: 8,
  },
  opt: {
    minHeight: 48,
    borderRadius: 24,
    borderWidth: 1,
    paddingHorizontal: 18,
    paddingVertical: 8,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
  },
  optPressed: { transform: [{ scale: 0.985 }] },
  optLabel: {
    flexShrink: 1,
    fontSize: 15,
    lineHeight: 19,
    fontWeight: "600",
  },
  optDetail: {
    fontSize: 13.5,
    lineHeight: 18,
    fontWeight: "500",
    textAlign: "right",
  },
  errorText: {
    marginTop: 8,
    fontSize: 13,
    lineHeight: 18,
    fontWeight: "500",
  },
  faceStack: { flexDirection: "row", alignItems: "center" },
  faceOverlap: { marginLeft: -8 },
});
