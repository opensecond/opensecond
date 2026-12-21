import { useState } from "react";
import { Alert, LayoutAnimation, Pressable, StyleSheet, View } from "react-native";
import { LiveDot } from "@/features/sessions/StatusMark";
import { CircularProgressRing, type RingState } from "@/features/tasks/CircularProgressRing";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { roomIslandTone, roomThreadStep, type RoomThread } from "./roomThreads";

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
  /** Starts open (for previews and tests); a tap toggles it after that. */
  initiallyOpen?: boolean;
}

function Dot({ tone }: { tone: "waiting" | "working" | "idle" }) {
  const { colors } = useTheme();
  if (tone === "idle") return <View style={[styles.dot, { backgroundColor: colors.textTertiary }]} />;
  return <LiveDot color={tone === "waiting" ? colors.statusWarning : colors.focal} />;
}

/** A thread's ring: its steps done, amber while it waits on you. */
function ThreadRing({ thread, state, size = 18 }: { thread: RoomThread; state?: RingState; size?: number }) {
  const own: RingState = thread.waiting ? "waiting" : thread.running ? "running" : thread.finished ? "done" : "idle";
  return <CircularProgressRing done={thread.planDone ?? 0} total={thread.planTotal ?? 0} state={state ?? own} size={size} />;
}

/**
 * A room's live agent work as a Dynamic Island: a small centered pill floating under the room's header (the lead thread,
 * its n/m and +N more) that opens into a floating card of what runs or waits on you, each with its own quick control. It hides on request, and draws nothing when nothing is live.
 */
export function RoomIsland({ threads, roomName, onOpen, onHide, onStop, onClearanceChange, initiallyOpen = false }: RoomIslandProps) {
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
  const lift = {
    backgroundColor: colors.surfaceL1,
    borderColor: colors.borderDefault,
    shadowColor: colors.shadow,
    shadowOpacity: scheme === "dark" ? 0.45 : 0.12,
  };

  return (
    <View testID="room-island" pointerEvents="box-none" style={StyleSheet.absoluteFill}>
      {open ? (
        <Pressable
          testID="room-island-backdrop"
          accessibilityRole="button"
          accessibilityLabel="Close"
          onPress={() => toggle(false)}
          style={StyleSheet.absoluteFill}
        />
      ) : null}
      <View pointerEvents="box-none" style={[styles.anchor, { paddingHorizontal: spacing.md }]}>
        {open ? (
          <View testID="room-island-card" style={[styles.card, lift]}>
            <Pressable
              onPress={() => toggle(false)}
              accessibilityRole="button"
              accessibilityLabel="Collapse"
              style={[styles.head, { gap: spacing.sm, paddingHorizontal: spacing.md }]}
            >
              <Dot tone={tone} />
              <Text variant="footnote" weight="600" numberOfLines={1} style={styles.shrink}>
                Active in {roomName}
              </Text>
              <Text variant="footnote" tone="tertiary" style={styles.count}>
                {threads.length}
              </Text>
              <View style={styles.flex} />
              <Pressable
                testID="room-island-hide"
                onPress={hide}
                accessibilityRole="button"
                accessibilityLabel="Hide"
                hitSlop={8}
                style={[styles.hide, { backgroundColor: colors.controlFill }]}
              >
                <Icon name="close" size={13} color={colors.textSecondary} />
                <Text variant="caption" weight="600" tone="secondary">
                  Hide
                </Text>
              </Pressable>
              <Icon name="chevron-up" size={16} color={colors.textTertiary} />
            </Pressable>
            <View style={[styles.list, { borderTopColor: colors.borderLight }]}>
              {threads.map((t) => (
                <Pressable
                  key={t.id}
                  testID={`room-thread-${t.task ?? t.session}`}
                  onPress={() => {
                    setOpen(false);
                    onOpen(t);
                  }}
                  accessibilityRole="button"
                  accessibilityLabel={`${t.title}, ${roomThreadStep(t)}`}
                  accessibilityHint="Opens the task thread"
                  style={({ pressed }) => [styles.row, { gap: spacing.sm, paddingHorizontal: spacing.md, opacity: pressed ? 0.7 : 1 }]}
                >
                  <View style={styles.rowDot}>
                    <ThreadRing thread={t} />
                  </View>
                  <View style={[styles.flex, { gap: 3 }]}>
                    <Text variant="callout" numberOfLines={1}>
                      {t.title}
                    </Text>
                    <Text variant="caption" tone="secondary" numberOfLines={1}>
                      {roomThreadStep(t)}
                    </Text>
                  </View>
                  {t.running || t.waiting ? (
                    <Pressable
                      testID={t.running ? `room-thread-stop-${t.task ?? t.session}` : `room-thread-review-${t.task ?? t.session}`}
                      onPress={() => {
                        if (t.running) stop(t);
                        else {
                          setOpen(false);
                          onOpen(t);
                        }
                      }}
                      accessibilityRole="button"
                      accessibilityLabel={t.running ? `Stop ${t.title}` : `Review ${t.title}`}
                      hitSlop={6}
                      style={[styles.control, { borderColor: t.running ? colors.borderDefault : colors.statusWarning }]}
                    >
                      <Text variant="caption" weight="600" style={t.running ? undefined : { color: colors.statusWarningText }}>
                        {t.running ? "Stop" : "Review"}
                      </Text>
                    </Pressable>
                  ) : (
                    <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
                  )}
                </Pressable>
              ))}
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
            style={[styles.pill, lift, { gap: spacing.sm }]}
          >
            <ThreadRing thread={lead} state={tone === "waiting" ? "waiting" : undefined} />
            <Text variant="footnote" weight="500" numberOfLines={1} style={styles.shrink}>
              {lead.title}
            </Text>
            {lead.planTotal ? (
              <View style={styles.progress}>
                <Text variant="caption" weight="600" tone="secondary" style={styles.count}>
                  {lead.planDone ?? 0}/{lead.planTotal}
                </Text>
              </View>
            ) : null}
            {more > 0 ? (
              <View testID="room-island-more" style={[styles.more, { backgroundColor: colors.controlFill }]}>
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
    shadowOffset: { width: 0, height: 8 },
    shadowRadius: 24,
    elevation: 8,
  },
  head: { minHeight: 44, flexDirection: "row", alignItems: "center" },
  list: { borderTopWidth: StyleSheet.hairlineWidth, paddingVertical: 4 },
  row: { minHeight: 56, paddingVertical: 8, flexDirection: "row", alignItems: "center" },
  rowDot: { alignSelf: "flex-start", paddingTop: 2 },
  dot: { width: 8, height: 8, margin: 3, borderRadius: 4 },
  progress: { flexDirection: "row", alignItems: "center", gap: 6 },
  more: { borderRadius: 999, paddingHorizontal: 6 },
  hide: { flexDirection: "row", alignItems: "center", gap: 3, borderRadius: 999, paddingHorizontal: 8, paddingVertical: 3 },
  pillHide: { marginLeft: 2, paddingLeft: 4 },
  control: { borderRadius: 999, borderWidth: 1, paddingHorizontal: 10, paddingVertical: 3 },
  flex: { flex: 1 },
  shrink: { flexShrink: 1 },
  count: { fontVariant: ["tabular-nums"] },
});

/**
 * While the island is hidden and work is still live in the room: a small ring in the room's header (the lead thread's
 * progress, amber when one waits on you). One tap brings the island back.
 */
export function IslandRestoreRing({ threads, onPress }: { threads: readonly RoomThread[]; onPress: () => void }) {
  const { colors } = useTheme();
  const live = threads.filter((t) => t.running || t.waiting);
  const lead = live[0];
  if (!lead) return null;
  const waiting = live.some((t) => t.waiting);
  return (
    <Pressable
      testID="room-island-restore"
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={`Show this room's live work, ${live.length} ${live.length === 1 ? "thread" : "threads"}`}
      hitSlop={8}
      style={[ringStyles.restore, { borderColor: colors.borderDefault, backgroundColor: colors.surfaceL1 }]}
    >
      <ThreadRing thread={lead} state={waiting ? "waiting" : undefined} size={16} />
      {live.length > 1 ? (
        <Text variant="caption" weight="600" tone="secondary" style={styles.count}>
          {live.length}
        </Text>
      ) : null}
    </Pressable>
  );
}

const ringStyles = StyleSheet.create({
  restore: { flexDirection: "row", alignItems: "center", gap: 4, height: 28, borderRadius: 14, borderWidth: 1, paddingHorizontal: 6 },
});
