import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import type { AgentRow } from "@/api";
import { agentCaption } from "@/features/approvals/model";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { GlassPill, GroupAvatar, Icon, TeammateAvatar, Text } from "@/ui";
import type { ChatFace, SessionMetaLine } from "./chatHeader";
import type { OpenSecondStatus } from "./status";

/**
 * The room's title capsule in the floating top bar: a glass capsule with its teammate's face (or the channel's own icon) and the room's name (for
 * Main, the name you gave your ember); a tap opens the conversation's settings (a thread's: its task). Kept calm: avatar and name only,
 * with an optional compact session metadata strip (`project · Device`, `branch`, `+A -R`, `#PR`).
 */
export function ChatTitle({
  name,
  subtitle = null,
  sessionMeta = null,
  showChevron = false,
  status,
  agent,
  face,
  working: _working = false,
  hint = "Opens this conversation's settings",
  onPress,
  onPressDevice,
}: {
  name: string;
  /** Optional topic line stacked below the agent's name (used in thread chats). */
  subtitle?: string | null;
  /** Optional compact session metadata (`project · Device`, `branch`, `+A -R`, `#PR`) shown under the title. */
  sessionMeta?: SessionMetaLine | null;
  /** Show a quiet trailing chevron inside the capsule (used when tapping opens thread info). */
  showChevron?: boolean;
  status: OpenSecondStatus;
  agent?: AgentRow;
  face: ChatFace;
  working?: boolean;
  /** What a tap does, read out. */
  hint?: string;
  onPress: () => void;
  /** Optional tap handler on the session device chip to open `MoveDeviceSheet`. */
  onPressDevice?: () => void;
}) {
  const { colors, warm } = useTheme();
  const caption = agent ? agentCaption(agent, status.text) : status.text;
  const asleep = agent !== undefined && !agent.enabled;
  const hasSubtitle = Boolean(subtitle && subtitle.trim().length > 0);
  const hasMeta = Boolean(sessionMeta && (sessionMeta.locationLabel || sessionMeta.branch || sessionMeta.diffLabel || sessionMeta.prLabel));
  const twoLine = hasSubtitle || hasMeta;

  const metaSpoken = hasMeta
    ? [sessionMeta?.locationLabel, sessionMeta?.branch, sessionMeta?.diffLabel, sessionMeta?.prLabel ? `PR ${sessionMeta.prLabel}` : null]
        .filter(Boolean)
        .join(", ")
    : "";

  const spokenLabel = hasSubtitle
    ? `${name}, ${subtitle}${metaSpoken ? `, ${metaSpoken}` : ""}`
    : hasMeta
      ? `${name}, ${metaSpoken}`
      : agent
        ? `${name}, agent, ${caption}`
        : `${name}, ${status.text}`;

  const prPillTone =
    sessionMeta?.prState === "merged"
      ? { bg: colors.statusInfoBg ?? colors.surfaceRaised, ink: colors.statusInfoText ?? colors.textSecondary }
      : sessionMeta?.prState === "open"
        ? { bg: colors.statusSuccessBg ?? colors.surfaceRaised, ink: colors.statusSuccessText ?? colors.textSecondary }
        : { bg: colors.surfaceRaised, ink: colors.textTertiary };

  const diffTokens = sessionMeta?.diffLabel ? sessionMeta.diffLabel.split(" ") : [];

  return (
    <GlassPill interactive style={{ height: twoLine ? warm.capsule + 4 : warm.capsule, maxWidth: twoLine ? 268 : 260 }}>
      <Pressable
        testID="chat-title"
        onPress={() => {
          inBackground(Haptics.selectionAsync(), "ChatTitle: selectionAsync");
          onPress();
        }}
        accessibilityRole="button"
        accessibilityLabel={spokenLabel}
        accessibilityHint={hint}
        hitSlop={4}
        style={({ pressed }) => [styles.fill, pressed && styles.pressed]}
      >
        <View style={[styles.row, twoLine && styles.rowTwoLine]}>
          {face.kind === "channel" ? (
            <GroupAvatar testID={`chat-header-group-avatar-${face.room}`} faces={face.faces} size={28} showRing={false} />
          ) : (
            <TeammateAvatar role={face.role} name={name} size={twoLine ? 30 : 26} state={asleep ? "sleep" : "idle"} />
          )}
          {twoLine ? (
            <View style={styles.textCol}>
              <Text
                numberOfLines={1}
                ellipsizeMode="tail"
                maxFontSizeMultiplier={barTextScale}
                style={[styles.titleTwoLine, { color: colors.text }]}
              >
                {name}
              </Text>
              {hasMeta && sessionMeta ? (
                <View testID="chat-title-meta" style={styles.metaRow}>
                  {sessionMeta.locationLabel ? (
                    onPressDevice ? (
                      <Pressable
                        testID="chat-title-device-chip"
                        onPress={(e) => {
                          e.stopPropagation?.();
                          inBackground(Haptics.selectionAsync(), "ChatTitle: device");
                          onPressDevice();
                        }}
                        accessibilityRole="button"
                        accessibilityLabel={`Move session from ${sessionMeta.locationLabel}`}
                        hitSlop={6}
                        style={({ pressed }) => [styles.locationGroup, pressed && styles.pressed]}
                      >
                        {sessionMeta.deviceIsCloud || sessionMeta.deviceOnline !== null ? (
                          <View
                            style={[
                              styles.livenessDot,
                              {
                                backgroundColor:
                                  sessionMeta.deviceIsCloud || sessionMeta.deviceOnline === true ? colors.done : colors.textTertiary,
                              },
                            ]}
                          />
                        ) : null}
                        <Text
                          numberOfLines={1}
                          ellipsizeMode="tail"
                          maxFontSizeMultiplier={barTextScale}
                          style={[styles.metaText, { color: colors.textSecondary }]}
                        >
                          {sessionMeta.locationLabel}
                        </Text>
                      </Pressable>
                    ) : (
                      <View style={styles.locationGroup}>
                        {sessionMeta.deviceIsCloud || sessionMeta.deviceOnline !== null ? (
                          <View
                            style={[
                              styles.livenessDot,
                              {
                                backgroundColor:
                                  sessionMeta.deviceIsCloud || sessionMeta.deviceOnline === true ? colors.done : colors.textTertiary,
                              },
                            ]}
                          />
                        ) : null}
                        <Text
                          numberOfLines={1}
                          ellipsizeMode="tail"
                          maxFontSizeMultiplier={barTextScale}
                          style={[styles.metaText, { color: colors.textSecondary }]}
                        >
                          {sessionMeta.locationLabel}
                        </Text>
                      </View>
                    )
                  ) : null}
                  {sessionMeta.branch ? (
                    <Text
                      numberOfLines={1}
                      ellipsizeMode="tail"
                      maxFontSizeMultiplier={barTextScale}
                      style={[styles.metaText, styles.branchText, { color: colors.textTertiary }]}
                    >
                      {sessionMeta.locationLabel ? `· ${sessionMeta.branch}` : sessionMeta.branch}
                    </Text>
                  ) : null}
                  {diffTokens.length > 0 ? (
                    <View style={styles.diffGroup}>
                      {diffTokens.map((tok) => (
                        <Text
                          key={tok}
                          numberOfLines={1}
                          maxFontSizeMultiplier={barTextScale}
                          style={[styles.diffText, { color: tok.startsWith("+") ? colors.done : colors.danger }]}
                        >
                          {tok}
                        </Text>
                      ))}
                    </View>
                  ) : null}
                  {sessionMeta.prLabel ? (
                    <View testID="chat-title-pr-pill" style={[styles.prPill, { backgroundColor: prPillTone.bg }]}>
                      <Text numberOfLines={1} maxFontSizeMultiplier={barTextScale} style={[styles.prText, { color: prPillTone.ink }]}>
                        {sessionMeta.prLabel}
                      </Text>
                    </View>
                  ) : null}
                </View>
              ) : (
                <Text
                  numberOfLines={1}
                  ellipsizeMode="tail"
                  maxFontSizeMultiplier={barTextScale}
                  style={[styles.subtitle, { color: colors.textSecondary }]}
                >
                  {subtitle}
                </Text>
              )}
            </View>
          ) : (
            <Text
              numberOfLines={1}
              ellipsizeMode="tail"
              maxFontSizeMultiplier={barTextScale}
              style={[styles.title, { color: colors.text }]}
            >
              {name}
            </Text>
          )}
          {showChevron ? <Icon name="chevron-down" size={14} color={colors.textTertiary} /> : null}
        </View>
      </Pressable>
    </GlassPill>
  );
}

/**
 * How far the title grows with Dynamic Type: it lives in a 44 pt capsule, as UIKit's own bar titles do, and those keep
 * their size; a larger name would spill out of the glass.
 */
const barTextScale = 1.15;

const styles = StyleSheet.create({
  fill: { flex: 1, justifyContent: "center" },
  pressed: { opacity: 0.6 },
  // The frames' capsule: 12 before the face, 18 after the name, 8 between.
  row: { flexDirection: "row", alignItems: "center", gap: 8, paddingLeft: 12, paddingRight: 18 },
  rowTwoLine: { gap: 9, paddingLeft: 10, paddingRight: 14 },
  textCol: { flexShrink: 1, justifyContent: "center", overflow: "hidden" },
  title: { fontSize: 16, lineHeight: 20, fontWeight: "600", letterSpacing: -0.29, flexShrink: 1 },
  titleTwoLine: { fontSize: 15.5, lineHeight: 19, fontWeight: "600", letterSpacing: -0.29 },
  subtitle: { fontSize: 13, lineHeight: 16, fontWeight: "400" },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 4, flexShrink: 1, overflow: "hidden" },
  locationGroup: { flexDirection: "row", alignItems: "center", gap: 4, flexShrink: 1 },
  livenessDot: { width: 5, height: 5, borderRadius: 2.5, flexShrink: 0 },
  metaText: { fontSize: 11.5, lineHeight: 14, fontWeight: "400", flexShrink: 1 },
  branchText: { maxWidth: 82 },
  diffGroup: { flexDirection: "row", alignItems: "center", gap: 3, flexShrink: 0 },
  diffText: { fontSize: 11, lineHeight: 14, fontWeight: "600" },
  prPill: { paddingHorizontal: 5, paddingVertical: 1, borderRadius: 999, flexShrink: 0 },
  prText: { fontSize: 10.5, lineHeight: 13, fontWeight: "600" },
});
