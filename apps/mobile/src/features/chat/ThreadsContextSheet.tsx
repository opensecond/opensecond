import { useState } from "react";
import { Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import Animated, { SlideInRight, useReducedMotion } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { LivePlanItem, RoomContextUsage } from "@/api";
import { useTheme } from "@/theme";
import { GlassCircle, Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";
import { chatCardSurface, chatInk, chatLift } from "./chatCard";
import type { RoomThread } from "./roomThreads";
import {
  THREADS_CONTEXT_TABS,
  contextFacts,
  inlinePlan,
  threadLine,
  workingThread,
  type ContextFile,
  type DiscussionLine,
  type InlineStep,
  type ThreadsContextTab,
} from "./threadsContext";

export interface ThreadsContextSheetProps {
  visible: boolean;
  onClose: () => void;
  threads: readonly RoomThread[];
  /** The live turn's plan: drawn as a checklist under the thread working now. */
  plan: readonly LivePlanItem[] | null | undefined;
  usage: RoomContextUsage | null | undefined;
  space?: string | null;
  agents?: readonly string[];
  onOpenThread: (thread: RoomThread) => void;
  initialTab?: ThreadsContextTab;
  /** The room's name, for "Pinned for …". */
  roomName?: string;
  /** What is pinned in the room, as chips; a tap jumps back to it. */
  pinned?: readonly { id: number; label: string }[];
  onJumpPinned?: (id: number) => void;
  /** The files sent in the conversation; a tap opens one. */
  files?: readonly ContextFile[];
  onOpenFile?: (file: ContextFile) => void;
  /** Two or more Agents talking here at once, each with its last words. */
  discussing?: readonly DiscussionLine[];
}

/**
 * The room's right sheet, [Threads • 2 | Context], as the frames slide it in over the dimmed conversation: a segmented
 * capsule and a glass ×, then either the room's threads (the working one first, its plan ticking inline; a sun dot on
 * any waiting on you), or what the conversation holds in mind: what is pinned, the files in it, the Agents discussing
 * now, and how full its memory is.
 */
export function ThreadsContextSheet({
  visible,
  onClose,
  threads,
  plan,
  usage,
  space,
  agents,
  onOpenThread,
  initialTab = "threads",
  roomName,
  pinned = [],
  onJumpPinned,
  files = [],
  onOpenFile,
  discussing = [],
}: ThreadsContextSheetProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const [tab, setTab] = useState<ThreadsContextTab>(initialTab);
  // Closed, it opens on its first side again next time.
  const close = () => {
    setTab(initialTab);
    onClose();
  };
  const working = workingThread(threads);
  const steps = inlinePlan(plan);
  const facts = contextFacts({ usage, space, agents });
  const waiting = threads.some((t) => t.waiting);
  const contextEmpty = facts.length === 0 && pinned.length === 0 && files.length === 0 && discussing.length === 0;
  return (
    <Modal visible={visible} transparent animationType="fade" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={[StyleSheet.absoluteFill, styles.scrim]} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <Animated.View
        entering={reduced ? undefined : SlideInRight.duration(260)}
        accessibilityViewIsModal
        style={[styles.panel, { backgroundColor: colors.background, borderColor: ink.line, shadowColor: warm.glassShadow }]}
      >
        <View pointerEvents="none" style={[styles.grab, { backgroundColor: ink.line2 }]} />
        <View style={[styles.head, { paddingTop: insets.top + 6 }]}>
          <View accessibilityRole="tablist" style={[styles.segments, { backgroundColor: ink.card2, borderColor: ink.line }]}>
            {THREADS_CONTEXT_TABS.map((option) => {
              const on = option.value === tab;
              const count = option.value === "threads" && threads.length > 0 ? threads.length : null;
              return (
                <Pressable
                  key={option.value}
                  testID={`threads-context-tab-${option.value}`}
                  onPress={() => setTab(option.value)}
                  accessibilityRole="tab"
                  accessibilityState={{ selected: on }}
                  accessibilityLabel={count !== null ? `${option.label}, ${count}${waiting ? ", one waits on you" : ""}` : option.label}
                  style={[styles.segment, on && [styles.segmentOn, { backgroundColor: ink.card, shadowColor: warm.glassShadow }]]}
                >
                  <Text style={[styles.segmentWords, { color: on ? colors.text : colors.textSecondary }]}>{option.label}</Text>
                  {count !== null ? (
                    <View style={styles.count}>
                      {waiting ? <View style={[styles.dot, { backgroundColor: warm.sun }]} /> : null}
                      <Text style={[styles.countWords, { color: colors.textSecondary }]}>{count}</Text>
                    </View>
                  ) : null}
                </Pressable>
              );
            })}
          </View>
          <View style={styles.spacer} />
          <GlassCircle testID="threads-context-close" icon="close" label="Close" size={38} onPress={close} />
        </View>
        <ScrollView
          testID={`threads-context-${tab}`}
          contentContainerStyle={[styles.body, { paddingBottom: insets.bottom + 24 }]}
          showsVerticalScrollIndicator={false}
        >
          {tab === "threads" ? (
            threads.length === 0 ? (
              <Text tone="secondary" style={styles.empty}>
                No threads are working here now.
              </Text>
            ) : (
              threads.map((t) => <ThreadCard key={t.id} thread={t} steps={t === working ? steps : []} onPress={() => onOpenThread(t)} />)
            )
          ) : contextEmpty ? (
            <Text tone="secondary" style={styles.empty}>
              Nothing to show yet: it fills in as the conversation goes.
            </Text>
          ) : (
            <>
              {pinned.length > 0 ? (
                <>
                  <Caption first>{roomName ? `Pinned for ${roomName}` : "Pinned here"}</Caption>
                  <View testID="context-pinned" style={styles.chips}>
                    {pinned.map((chip) => (
                      <Pressable
                        key={chip.id}
                        onPress={onJumpPinned ? () => onJumpPinned(chip.id) : undefined}
                        accessibilityRole="button"
                        accessibilityLabel={`Pinned: ${chip.label}`}
                        accessibilityHint="Shows it in the conversation"
                        style={({ pressed }) => [
                          styles.chip,
                          { backgroundColor: ink.card2, borderColor: ink.line, opacity: pressed ? 0.7 : 1 },
                        ]}
                      >
                        <Icon name="pin-outline" size={13} color={colors.textSecondary} />
                        <Text numberOfLines={1} style={[styles.chipWords, { color: colors.text }]}>
                          {chip.label}
                        </Text>
                      </Pressable>
                    ))}
                  </View>
                </>
              ) : null}
              {files.length > 0 ? (
                <>
                  <Caption first={pinned.length === 0}>Files in this chat</Caption>
                  <View testID="context-files" style={[chatCardSurface(theme, 18), styles.clip]}>
                    {files.map((f, i) => (
                      <Pressable
                        key={f.key}
                        onPress={onOpenFile ? () => onOpenFile(f) : undefined}
                        accessibilityRole="button"
                        accessibilityLabel={`${f.file.name}, ${f.line}`}
                        style={({ pressed }) => [
                          styles.fileRow,
                          i > 0 && { borderTopWidth: 1, borderTopColor: ink.line },
                          pressed && { backgroundColor: ink.card2 },
                        ]}
                      >
                        <View style={[styles.tile, { backgroundColor: ink.card2, borderColor: ink.line }]}>
                          <Icon
                            name={
                              f.file.kind === "image" ? "image-outline" : f.file.kind === "video" ? "videocam-outline" : "document-outline"
                            }
                            size={16}
                            color={colors.text}
                          />
                        </View>
                        <View style={styles.flex}>
                          <Text numberOfLines={1} style={[styles.fileName, { color: colors.text }]}>
                            {f.file.name}
                          </Text>
                          <Text numberOfLines={1} style={[styles.small, { color: colors.textSecondary }]}>
                            {f.line}
                          </Text>
                        </View>
                      </Pressable>
                    ))}
                  </View>
                </>
              ) : null}
              {discussing.length > 0 ? <Discussion lines={discussing} /> : null}
              {facts.length > 0 ? (
                <>
                  <Caption first={pinned.length === 0 && files.length === 0 && discussing.length === 0}>In mind</Caption>
                  <View style={[chatCardSurface(theme, 18), styles.clip]}>
                    {facts.map((f, i) => (
                      <View key={f.label} style={[styles.factRow, i > 0 && { borderTopWidth: 1, borderTopColor: ink.line }]}>
                        <Text style={[styles.small, { color: colors.textSecondary }]}>{f.label}</Text>
                        <Text style={[styles.fact, { color: colors.text }]}>{f.value}</Text>
                      </View>
                    ))}
                  </View>
                </>
              ) : null}
            </>
          )}
        </ScrollView>
      </Animated.View>
    </Modal>
  );
}

/** A section's small label in the sheet, sentence case and muted. */
function Caption({ children, first = false }: { children: string; first?: boolean }) {
  const { colors } = useTheme();
  return (
    <Text accessibilityRole="header" style={[styles.caption, { color: colors.textSecondary, marginTop: first ? 0 : 14 }]}>
      {children}
    </Text>
  );
}

/** "Agents discussing": each Agent talking here now, its face, its name and its last words, with a live dot. */
function Discussion({ lines }: { lines: readonly DiscussionLine[] }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  return (
    <View testID="context-discussing" style={[chatCardSurface(theme, 22), chatLift(theme), styles.discussion]}>
      <View style={styles.discussionHead}>
        <Text style={[styles.discussionTitle, { color: colors.text }]}>Agents discussing</Text>
        <View style={styles.live}>
          <View style={[styles.dot, { backgroundColor: warm.okDot }]} />
          <Text style={[styles.liveWords, { color: colors.statusSuccess }]}>Live</Text>
        </View>
      </View>
      {lines.map((l) => (
        <View key={l.id} style={styles.said} accessible accessibilityLabel={`${l.name}: ${l.line}`}>
          <TeammateAvatar role={castRoleFor({ id: l.id, name: l.name, lead: l.id === "main" })} name={l.name} size={22} />
          <View style={styles.flex}>
            <Text style={[styles.who, { color: colors.textSecondary }]}>{l.name}</Text>
            <Text style={[styles.saidWords, { color: colors.text }]}>{l.line}</Text>
          </View>
        </View>
      ))}
    </View>
  );
}

function ThreadCard({ thread, steps, onPress }: { thread: RoomThread; steps: readonly InlineStep[]; onPress: () => void }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const line = threadLine(thread);
  return (
    <Pressable
      testID={`thread-card-${thread.id}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[thread.title, line].filter(Boolean).join(", ")}
      style={({ pressed }) => [chatCardSurface(theme, 22), styles.thread, pressed && { backgroundColor: ink.card2 }]}
    >
      <View style={styles.threadHead}>
        {thread.waiting ? <View style={[styles.dotLarge, { backgroundColor: warm.sun }]} /> : null}
        {thread.running ? <View style={[styles.dotLarge, { backgroundColor: warm.work }]} /> : null}
        <Text numberOfLines={1} style={[styles.threadTitle, { color: colors.text }]}>
          {thread.title}
        </Text>
        <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
      </View>
      {line ? (
        <Text numberOfLines={2} style={[styles.small, { color: colors.textSecondary }]}>
          {line}
        </Text>
      ) : null}
      {steps.length > 0 ? (
        <View testID="thread-inline-plan" accessibilityRole="list" style={styles.plan}>
          {steps.map((s) => (
            <View key={s.id} style={styles.step} accessibilityLabel={`${s.title}, ${s.mark === "doing" ? "on it now" : s.mark}`}>
              {s.mark === "done" ? (
                <View style={[styles.disc, { backgroundColor: ink.card2 }]}>
                  <Icon name="checkmark" size={11} color={colors.statusSuccess} weight="bold" />
                </View>
              ) : s.mark === "failed" ? (
                <View style={[styles.disc, { backgroundColor: colors.statusErrorBg }]}>
                  <Icon name="close" size={11} color={colors.danger} weight="bold" />
                </View>
              ) : (
                <View style={[styles.disc, styles.ring, { borderColor: s.mark === "doing" ? warm.work : ink.line2 }]} />
              )}
              <Text
                numberOfLines={2}
                style={[
                  styles.stepWords,
                  { color: s.mark === "doing" ? colors.text : colors.textSecondary },
                  s.mark === "doing" && styles.stepOn,
                  s.mark === "skipped" && styles.struck,
                ]}
              >
                {s.title}
              </Text>
            </View>
          ))}
        </View>
      ) : null}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1, minWidth: 0 },
  scrim: { backgroundColor: "rgba(0, 0, 0, 0.32)" },
  // The frames' right sheet: 30 of the conversation left showing, round 32 on its leading corners.
  panel: {
    position: "absolute",
    top: 0,
    bottom: 0,
    left: 30,
    right: 0,
    borderLeftWidth: 1,
    borderTopLeftRadius: 32,
    borderBottomLeftRadius: 32,
    overflow: "hidden",
    shadowOpacity: 0.3,
    shadowRadius: 30,
    shadowOffset: { width: -12, height: 0 },
    elevation: 12,
  },
  grab: { position: "absolute", left: 8, top: "50%", width: 5, height: 44, marginTop: -22, borderRadius: 9 },
  head: { flexDirection: "row", alignItems: "center", gap: 8, paddingLeft: 18, paddingRight: 14, paddingBottom: 10 },
  segments: { flexDirection: "row", height: 40, borderRadius: 999, borderWidth: 1, padding: 3 },
  segment: { flexDirection: "row", alignItems: "center", gap: 6, paddingHorizontal: 14, borderRadius: 999 },
  segmentOn: { shadowOpacity: 0.12, shadowRadius: 8, shadowOffset: { width: 0, height: 3 }, elevation: 2 },
  segmentWords: { fontSize: 14.5, lineHeight: 19, fontWeight: "600" },
  count: { flexDirection: "row", alignItems: "center", gap: 4 },
  countWords: { fontSize: 12, lineHeight: 16, fontWeight: "600" },
  spacer: { flex: 1 },
  body: { paddingLeft: 18, paddingRight: 16, paddingTop: 4, gap: 0 },
  empty: { paddingTop: 8 },
  caption: { fontSize: 13, lineHeight: 17, fontWeight: "600", marginHorizontal: 4, marginBottom: 8 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    height: 32,
    maxWidth: "100%",
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 12,
  },
  chipWords: { flexShrink: 1, fontSize: 13.5, lineHeight: 18, fontWeight: "500" },
  clip: { overflow: "hidden" },
  fileRow: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 50, paddingHorizontal: 12, paddingVertical: 8 },
  tile: { width: 30, height: 30, borderRadius: 9, borderWidth: 1, alignItems: "center", justifyContent: "center" },
  fileName: { fontSize: 14.5, lineHeight: 19, fontWeight: "600", letterSpacing: -0.26 },
  small: { fontSize: 13, lineHeight: 17 },
  factRow: { paddingHorizontal: 12, paddingVertical: 10, gap: 2 },
  fact: { fontSize: 14.5, lineHeight: 19 },
  discussion: { marginTop: 14, padding: 13, gap: 10 },
  discussionHead: { flexDirection: "row", alignItems: "center", gap: 8 },
  discussionTitle: { flex: 1, fontSize: 14.5, lineHeight: 19, fontWeight: "600" },
  live: { flexDirection: "row", alignItems: "center", gap: 5 },
  liveWords: { fontSize: 12, lineHeight: 16, fontWeight: "600" },
  dot: { width: 6, height: 6, borderRadius: 3 },
  said: { flexDirection: "row", gap: 9, alignItems: "flex-start" },
  who: { fontSize: 12.5, lineHeight: 16, fontWeight: "600" },
  saidWords: { fontSize: 13.5, lineHeight: 19 },
  thread: { padding: 14, gap: 4, marginBottom: 10 },
  threadHead: { flexDirection: "row", alignItems: "center", gap: 8 },
  threadTitle: { flex: 1, fontSize: 15.5, lineHeight: 20, fontWeight: "600", letterSpacing: -0.28 },
  dotLarge: { width: 8, height: 8, borderRadius: 4 },
  plan: { paddingTop: 6 },
  step: { flexDirection: "row", alignItems: "center", gap: 10, minHeight: 30 },
  disc: { width: 18, height: 18, borderRadius: 9, alignItems: "center", justifyContent: "center" },
  ring: { borderWidth: 2 },
  stepWords: { flex: 1, fontSize: 14, lineHeight: 18 },
  stepOn: { fontWeight: "600" },
  struck: { textDecorationLine: "line-through" },
});
