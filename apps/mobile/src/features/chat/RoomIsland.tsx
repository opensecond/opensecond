import { useState } from "react";
import { Alert, LayoutAnimation, Pressable, StyleSheet, View } from "react-native";
import { LiveRing } from "@/features/liveWork/LiveRing";
import { LiveDot } from "@/features/sessions/StatusMark";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { roomIslandTone, roomThreadSummary, type RoomThread } from "./roomThreads";

const PILL_HEIGHT = 34;
/** The air above the pill, and kept clear under it. */
const PILL_GAP = 8;

/** The space the compact island takes at the top of a room until its pill is measured: the pill and the air around it. */
export const ROOM_ISLAND_CLEARANCE = PILL_GAP + PILL_HEIGHT + PILL_GAP;

export interface RoomIslandProps {
  threads: readonly RoomThread[];
  roomName: string;
  onOpen: (thread: RoomThread) => void;
  /** Hide the island out of the chat (it comes back when something new goes live). */
  onHide: () => void;
  /** Stop a running thread (asked first). */
  onStop: (thread: RoomThread) => void;
  /** The space the compact island takes, as drawn (its pill grows with the text size); its open card floats, so not that. */
  onClearanceChange?: (height: number) => void;
  /** Distance from the top of the screen to anchor the pill/card while letting the open backdrop scrim cover the full screen cleanly. */
  topOffset?: number;
  /** Starts open (for previews and tests); a tap toggles it after that. */
  initiallyOpen?: boolean;
}

function Dot({ tone }: { tone: "waiting" | "working" | "idle" }) {
  const { colors } = useTheme();
  if (tone === "working") return <LiveDot color={colors.focal} />;
  return <View style={[styles.dot, { backgroundColor: tone === "waiting" ? colors.statusWarning : colors.textTertiary }]} />;
}

/** A thread conversation cue: a branch icon in a soft rounded badge with a crisp live/waiting status dot. */
function ThreadBadge({
  tone,
  compact = false,
  surface,
  chipFill,
  borderColor,
  waitingBorder,
}: {
  tone: "waiting" | "working" | "done" | "idle";
  compact?: boolean;
  surface: string;
  chipFill: string;
  borderColor: string;
  waitingBorder: string;
}) {
  const { colors } = useTheme();
  const waiting = tone === "waiting";
  const working = tone === "working";
  const done = tone === "done";
  const iconColor = waiting
    ? colors.statusWarningText
    : working
      ? (colors.text ?? colors.textSecondary)
      : done
        ? (colors.statusSuccess ?? colors.focal)
        : colors.textSecondary;
  const bg = waiting ? colors.statusWarningBg : chipFill;
  const edge = waiting ? waitingBorder : borderColor;
  const boxStyle = compact ? styles.threadBadgeSm : styles.threadBadge;
  const dotColor = waiting ? colors.statusWarning : working ? colors.focal : done ? (colors.statusSuccess ?? colors.focal) : null;
  return (
    <View testID={compact ? "room-pill-thread-badge" : "room-thread-badge"} style={[boxStyle, { backgroundColor: bg, borderColor: edge }]}>
      <Icon name="git-branch-outline" size={compact ? 12 : 16} color={iconColor} />
      {dotColor ? (
        <View style={[compact ? styles.statusDotSm : styles.statusDot, { backgroundColor: dotColor, borderColor: surface }]} />
      ) : null}
    </View>
  );
}

function rowTone(thread: RoomThread): "waiting" | "working" | "done" | "idle" {
  return thread.waiting ? "waiting" : thread.running ? "working" : thread.finished ? "done" : "idle";
}

/**
 * A room's live agent work as a Dynamic Island: a small centered pill floating under the room's header (the lead thread,
 * its n/m and +N more) that opens into a floating card of what runs or waits on you, each with its own quick control. It hides on request, and draws nothing when nothing is live.
 */
export function RoomIsland({
  threads,
  roomName,
  onOpen,
  onHide,
  onStop,
  onClearanceChange,
  topOffset = 0,
  initiallyOpen = false,
}: RoomIslandProps) {
  const { colors, spacing, scheme } = useTheme();
  const [open, setOpen] = useState(initiallyOpen);
  if (threads.length === 0) return null;
  const lead = threads[0]!;
  const more = threads.length - 1;
  const tone = roomIslandTone(threads);
  const toggle = (next: boolean) => {
    LayoutAnimation.configureNext(LayoutAnimation.Presets.easeInEaseOut);
    setOpen(next);
  };
  const hide = () => {
    LayoutAnimation.configureNext(LayoutAnimation.Presets.easeInEaseOut);
    setOpen(false);
    onHide();
  };
  const stop = (t: RoomThread) =>
    Alert.alert(`Stop work on "${t.title}"?`, "It ends where it is; you can start it again later.", [
      { text: "Cancel", style: "cancel" },
      { text: "Stop", style: "destructive", onPress: () => onStop(t) },
    ]);
  const dark = scheme === "dark";
  const padX = spacing.lg ?? 16;
  const surface = colors.surfaceL2 ?? colors.surfaceL1;
  const cardBorder = dark ? (colors.borderHeavy ?? colors.borderDefault) : colors.borderDefault;
  const pillBorder = dark ? (colors.controlEdge ?? colors.borderDefault) : colors.borderDefault;
  const dividerColor = dark ? colors.borderDefault : colors.borderLight;
  const chipFill = dark ? (colors.controlActive ?? colors.controlFill) : colors.controlFill;
  const scrimColor = dark ? "rgba(0, 0, 0, 0.56)" : "rgba(0, 0, 0, 0.24)";
  const reviewBorder = dark ? "rgba(228, 181, 88, 0.38)" : "rgba(184, 106, 10, 0.32)";
  const cardLift = {
    backgroundColor: surface,
    borderColor: cardBorder,
    shadowColor: colors.shadow,
    shadowOpacity: dark ? 0.65 : 0.16,
  };
  const pillLift = {
    backgroundColor: surface,
    borderColor: pillBorder,
    shadowColor: colors.shadow,
    shadowOpacity: dark ? 0.5 : 0.12,
  };

  return (
    <View testID="room-island" pointerEvents="box-none" style={StyleSheet.absoluteFill}>
      {open ? (
        <Pressable
          testID="room-island-backdrop"
          accessibilityRole="button"
          accessibilityLabel="Close"
          onPress={() => toggle(false)}
          style={[StyleSheet.absoluteFill, { backgroundColor: scrimColor }]}
        />
      ) : null}
      <View pointerEvents="box-none" style={[styles.anchor, { marginTop: topOffset, paddingHorizontal: spacing.md }]}>
        {open ? (
          <View testID="room-island-card" style={[styles.card, cardLift]}>
            <View style={[styles.head, { paddingHorizontal: padX, gap: spacing.sm }]}>
              <Pressable
                onPress={() => toggle(false)}
                accessibilityRole="button"
                accessibilityLabel="Collapse"
                style={[styles.headMain, { gap: spacing.sm }]}
              >
                <Dot tone={tone} />
                <Text variant="footnote" weight="600" numberOfLines={1} style={styles.shrink}>
                  Active in {roomName}
                </Text>
                <View testID="room-island-count" style={[styles.countBadge, { backgroundColor: chipFill }]}>
                  <Text variant="caption" weight="600" tone="secondary" style={styles.count}>
                    {threads.length}
                  </Text>
                </View>
              </Pressable>
              <View style={styles.headActions}>
                <Pressable
                  testID="room-island-hide"
                  onPress={hide}
                  accessibilityRole="button"
                  accessibilityLabel="Hide"
                  hitSlop={8}
                  style={({ pressed }) => [styles.hide, { backgroundColor: chipFill, opacity: pressed ? 0.72 : 1 }]}
                >
                  <Text variant="caption" weight="600" tone="secondary">
                    Hide
                  </Text>
                </Pressable>
                <Pressable
                  testID="room-island-collapse"
                  onPress={() => toggle(false)}
                  accessibilityRole="button"
                  accessibilityLabel="Collapse"
                  hitSlop={8}
                  style={({ pressed }) => [styles.collapseBtn, { backgroundColor: chipFill, opacity: pressed ? 0.72 : 1 }]}
                >
                  <Icon name="chevron-up" size={14} color={colors.textSecondary} />
                </Pressable>
              </View>
            </View>
            <View style={[styles.list, { borderTopColor: dividerColor }]}>
              {threads.map((t, index) => {
                const summary = roomThreadSummary(t);
                return (
                  <View key={t.id}>
                    {index > 0 ? (
                      <View
                        testID="room-island-divider"
                        style={[styles.divider, { backgroundColor: dividerColor, marginHorizontal: padX }]}
                      />
                    ) : null}
                    <Pressable
                      testID={`room-thread-${t.task ?? t.session}`}
                      onPress={() => {
                        setOpen(false);
                        onOpen(t);
                      }}
                      accessibilityRole="button"
                      accessibilityLabel={`${t.title}, ${summary}`}
                      accessibilityHint="Opens the thread conversation"
                      style={({ pressed }) => [styles.row, { gap: spacing.md, paddingHorizontal: padX, opacity: pressed ? 0.72 : 1 }]}
                    >
                      <View testID="room-thread-indicator" style={styles.rowIndicator}>
                        <ThreadBadge
                          tone={rowTone(t)}
                          surface={surface}
                          chipFill={chipFill}
                          borderColor={pillBorder}
                          waitingBorder={reviewBorder}
                        />
                      </View>
                      <View style={[styles.flex, styles.rowText]}>
                        <Text variant="callout" weight="500" numberOfLines={1}>
                          {t.title}
                        </Text>
                        <Text variant="caption" tone="secondary" numberOfLines={1}>
                          {summary}
                        </Text>
                      </View>
                      {t.waiting ? (
                        <Pressable
                          testID={`room-thread-review-${t.task ?? t.session}`}
                          onPress={() => {
                            setOpen(false);
                            onOpen(t);
                          }}
                          accessibilityRole="button"
                          accessibilityLabel={`Reply in ${t.title}`}
                          hitSlop={6}
                          style={({ pressed }) => [
                            styles.control,
                            { backgroundColor: colors.statusWarningBg, borderColor: reviewBorder },
                            pressed && { opacity: 0.72 },
                          ]}
                        >
                          <Text variant="caption" weight="600" style={{ color: colors.statusWarningText }}>
                            Reply
                          </Text>
                        </Pressable>
                      ) : t.running ? (
                        <View style={styles.rowActions}>
                          <Pressable
                            testID={`room-thread-stop-${t.task ?? t.session}`}
                            onPress={() => stop(t)}
                            accessibilityRole="button"
                            accessibilityLabel={`Stop ${t.title}`}
                            hitSlop={6}
                            style={({ pressed }) => [
                              styles.control,
                              { backgroundColor: chipFill, borderColor: pillBorder },
                              pressed && { opacity: 0.72 },
                            ]}
                          >
                            <Text variant="caption" weight="600">
                              Stop
                            </Text>
                          </Pressable>
                          <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
                        </View>
                      ) : (
                        <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
                      )}
                    </Pressable>
                  </View>
                );
              })}
            </View>
          </View>
        ) : (
          <Pressable
            testID="room-island-pill"
            onLayout={(e) => onClearanceChange?.(Math.ceil(e.nativeEvent.layout.y + e.nativeEvent.layout.height) + PILL_GAP)}
            onPress={() => toggle(true)}
            accessibilityRole="button"
            accessibilityState={{ expanded: false }}
            accessibilityLabel={`Active in ${roomName}: ${lead.title}${more > 0 ? `, and ${more} more` : ""}`}
            style={[styles.pill, pillLift, { gap: spacing.sm }]}
          >
            <ThreadBadge tone={tone} compact surface={surface} chipFill={chipFill} borderColor={pillBorder} waitingBorder={reviewBorder} />
            <Text variant="footnote" weight="500" numberOfLines={1} style={styles.shrink}>
              {lead.title}
            </Text>
            {lead.planTotal && (lead.planDone ?? 0) > 0 ? (
              <View style={styles.progress}>
                <Text variant="caption" weight="600" tone="secondary" style={styles.count}>
                  {lead.planDone}/{lead.planTotal}
                </Text>
              </View>
            ) : null}
            {more > 0 ? (
              <View testID="room-island-more" style={[styles.more, { backgroundColor: chipFill }]}>
                <Text variant="caption" weight="600" tone="secondary" style={styles.count}>
                  +{more}
                </Text>
              </View>
            ) : null}
            <Icon name="chevron-down" size={13} color={colors.textTertiary} />
            <Pressable
              testID="room-island-pill-hide"
              onPress={hide}
              accessibilityRole="button"
              accessibilityLabel="Hide"
              hitSlop={10}
              style={styles.pillHide}
            >
              <Icon name="close" size={13} color={colors.textTertiary} />
            </Pressable>
          </Pressable>
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  anchor: { alignItems: "center", paddingTop: PILL_GAP },
  pill: {
    minHeight: PILL_HEIGHT,
    maxWidth: 440,
    borderRadius: PILL_HEIGHT / 2,
    borderWidth: 1,
    paddingLeft: 12,
    paddingRight: 10,
    flexDirection: "row",
    alignItems: "center",
    shadowOffset: { width: 0, height: 4 },
    shadowRadius: 12,
    elevation: 4,
  },
  card: {
    width: "100%",
    maxWidth: 468,
    borderRadius: 20,
    borderWidth: 1,
    overflow: "hidden",
    shadowOffset: { width: 0, height: 12 },
    shadowRadius: 28,
    elevation: 12,
  },
  head: { minHeight: 48, paddingVertical: 10, flexDirection: "row", alignItems: "center" },
  headMain: { flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center" },
  headActions: { flexDirection: "row", alignItems: "center", gap: 8, flexShrink: 0 },
  countBadge: { minWidth: 20, height: 20, borderRadius: 10, paddingHorizontal: 6, alignItems: "center", justifyContent: "center" },
  list: { borderTopWidth: StyleSheet.hairlineWidth, paddingVertical: 4 },
  divider: { height: StyleSheet.hairlineWidth },
  row: { minHeight: 60, paddingVertical: 12, flexDirection: "row", alignItems: "center" },
  rowIndicator: { alignItems: "center", justifyContent: "center", flexShrink: 0 },
  threadBadge: {
    width: 32,
    height: 32,
    borderRadius: 11,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  threadBadgeSm: {
    width: 22,
    height: 22,
    borderRadius: 7,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  statusDot: { position: "absolute", bottom: -2, right: -2, width: 9, height: 9, borderRadius: 4.5, borderWidth: 1.5 },
  statusDotSm: { position: "absolute", bottom: -1.5, right: -1.5, width: 7, height: 7, borderRadius: 3.5, borderWidth: 1.5 },
  rowActions: { flexDirection: "row", alignItems: "center", gap: 6, flexShrink: 0 },
  rowText: { minWidth: 0, gap: 2 },
  dot: { width: 8, height: 8, margin: 3, borderRadius: 4 },
  progress: { flexDirection: "row", alignItems: "center", gap: 6 },
  more: { borderRadius: 999, paddingHorizontal: 6 },
  hide: { height: 28, borderRadius: 14, paddingHorizontal: 11, alignItems: "center", justifyContent: "center" },
  collapseBtn: { width: 28, height: 28, borderRadius: 14, alignItems: "center", justifyContent: "center" },
  pillHide: { marginLeft: 2, paddingLeft: 4 },
  control: {
    minHeight: 30,
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 13,
    paddingVertical: 5,
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  flex: { flex: 1 },
  shrink: { flexShrink: 1 },
  count: { fontVariant: ["tabular-nums"] },
});

/**
 * While the island is hidden and work is still live in the room: a small ring in the room's header (the lead thread's
 * progress, amber when one waits on you). One tap brings the island back.
 */
export function IslandRestoreRing({ threads, onPress }: { threads: readonly RoomThread[]; onPress: () => void }) {
  const live = threads.filter((t) => t.running || t.waiting);
  const lead = live[0];
  if (!lead) return null;
  const waiting = live.some((t) => t.waiting);
  return (
    <LiveRing
      testID="room-island-restore"
      done={lead.planDone ?? 0}
      total={lead.planTotal ?? 0}
      state={waiting ? "waiting" : "running"}
      count={live.length}
      label={`Show this room's live work, ${live.length} ${live.length === 1 ? "thread" : "threads"}`}
      onPress={onPress}
    />
  );
}
