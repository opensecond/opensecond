import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import type { AgentRow } from "@/api";
import { agentCaption } from "@/features/approvals/model";
import { ChannelIcon } from "@/features/notifications/ChannelIcon";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { GlassPill, TeammateAvatar, Text } from "@/ui";
import type { ChatFace } from "./chatHeader";
import type { OpenSecondStatus } from "./status";

/**
 * The room's title capsule in the floating top bar: a glass capsule with its teammate's face (or the channel's own icon) and the room's name (for
 * Main, the name you gave your ember); a tap opens the conversation's settings (a thread's: its task). What OpenSecond is doing there is read out with it, and a
 * working room's face wears its blue dot. An agent's room says it is one, and who the agent works for.
 */
export function ChatTitle({
  name,
  status,
  agent,
  face,
  working = false,
  hint = "Opens this conversation's settings",
  onPress,
}: {
  name: string;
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
  return (
    <GlassPill interactive style={{ height: warm.capsule, maxWidth: 260 }}>
      <Pressable
        testID="chat-title"
        onPress={() => {
          inBackground(Haptics.selectionAsync(), "ChatTitle: selectionAsync");
          onPress();
        }}
        accessibilityRole="button"
        accessibilityLabel={agent ? `${name}, agent, ${caption}` : `${name}, ${status.text}`}
        accessibilityHint={hint}
        hitSlop={4}
        style={({ pressed }) => [styles.fill, pressed && styles.pressed]}
      >
        <View style={styles.row}>
          {face.kind === "channel" ? (
            <ChannelIcon room={face.room} name={name} icon={face.icon} working={working} size={26} />
          ) : (
            <TeammateAvatar role={face.role} name={name} size={26} state={asleep ? "sleep" : working ? "working" : "idle"} />
          )}
          <Text numberOfLines={1} maxFontSizeMultiplier={barTextScale} style={[styles.title, { color: colors.text }]}>
            {name}
          </Text>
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
  title: { fontSize: 16, lineHeight: 20, fontWeight: "600", letterSpacing: -0.29, flexShrink: 1 },
});
