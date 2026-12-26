import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import type { AgentRow } from "@/api";
import { agentCaption } from "@/features/approvals/model";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { GlassPill, GroupAvatar, Icon, TeammateAvatar, Text } from "@/ui";
import type { ChatFace } from "./chatHeader";
import type { OpenSecondStatus } from "./status";

/**
 * The room's title capsule in the floating top bar: a glass capsule with its teammate's face (or the channel's own icon) and the room's name (for
 * Main, the name you gave your ember); a tap opens the conversation's settings (a thread's: its task). Kept calm: avatar and name only.
 */
export function ChatTitle({
  name,
  subtitle = null,
  showChevron = false,
  status,
  agent,
  face,
  working: _working = false,
  hint = "Opens this conversation's settings",
  onPress,
}: {
  name: string;
  /** Optional topic line stacked below the agent's name (used in thread chats). */
  subtitle?: string | null;
  /** Show a quiet trailing chevron inside the capsule (used when tapping opens thread info). */
  showChevron?: boolean;
  status: OpenSecondStatus;
  agent?: AgentRow;
  face: ChatFace;
  working?: boolean;
  /** What a tap does, read out. */
  hint?: string;
  onPress: () => void;
}) {
  const { colors, warm } = useTheme();
  const caption = agent ? agentCaption(agent, status.text) : status.text;
  const asleep = agent !== undefined && !agent.enabled;
  const twoLine = Boolean(subtitle && subtitle.trim().length > 0);
  return (
    <GlassPill interactive style={{ height: twoLine ? warm.capsule + 4 : warm.capsule, maxWidth: twoLine ? 268 : 260 }}>
      <Pressable
        testID="chat-title"
        onPress={() => {
          inBackground(Haptics.selectionAsync(), "ChatTitle: selectionAsync");
          onPress();
        }}
        accessibilityRole="button"
        accessibilityLabel={twoLine ? `${name}, ${subtitle}` : agent ? `${name}, agent, ${caption}` : `${name}, ${status.text}`}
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
              <Text numberOfLines={1} maxFontSizeMultiplier={barTextScale} style={[styles.titleTwoLine, { color: colors.text }]}>
                {name}
              </Text>
              <Text numberOfLines={1} maxFontSizeMultiplier={barTextScale} style={[styles.subtitle, { color: colors.textSecondary }]}>
                {subtitle}
              </Text>
            </View>
          ) : (
            <Text numberOfLines={1} maxFontSizeMultiplier={barTextScale} style={[styles.title, { color: colors.text }]}>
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
  textCol: { flexShrink: 1, justifyContent: "center" },
  title: { fontSize: 16, lineHeight: 20, fontWeight: "600", letterSpacing: -0.29, flexShrink: 1 },
  titleTwoLine: { fontSize: 16, lineHeight: 19, fontWeight: "600", letterSpacing: -0.29 },
  subtitle: { fontSize: 13, lineHeight: 16, fontWeight: "400" },
});
