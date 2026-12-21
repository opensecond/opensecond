import { useState, type ReactNode } from "react";
import { Pressable, StyleSheet, View, useWindowDimensions, type LayoutChangeEvent } from "react-native";
import { useTheme } from "@/theme";
import { ActionSheet, FloatingTopBar, GlassCircle, GlassPill, Icon, Text } from "@/ui";
import type { ChatHeaderLeftState, ChatMenuItem } from "./chatHeader";

export interface ChatTopBarProps {
  left: ChatHeaderLeftState;
  /** Back: to the thread's parent room, or to your team. */
  onBack: () => void;
  /** A long press on back (outside a thread) opens the channel switcher. */
  onBackLong?: () => void;
  /** The title capsule, given the width it may take between the edges. */
  title: (maxWidth: number) => ReactNode;
  /** Live work running anywhere, beside the menu circle (the live pill, the island's ring); nothing at rest. */
  live?: ReactNode;
  menu: readonly ChatMenuItem[];
  onMenu: (id: ChatMenuItem["id"]) => void;
  /** A sun dot on the menu circle: something behind it waits on you. */
  waiting: boolean;
  /** How far under the bar the room pins more (its status, runtime and pinned bars): the veil holds behind them too. */
  below?: number;
}

/**
 * The room's floating top bar, as iOS 26 draws it: no bar, a glass back circle at the left, the room's title capsule in
 * the middle, and at the right one ••• circle holding what the bar used to (agents, approvals, threads, notifications,
 * the node card, running on a device), its sun dot lit while one of them waits on you.
 */
export function ChatTopBar({ left, onBack, onBackLong, title, live, menu, onMenu, waiting, below }: ChatTopBarProps) {
  const { spacing, warm } = useTheme();
  const { width } = useWindowDimensions();
  const [open, setOpen] = useState(false);
  const [rightWidth, setRightWidth] = useState(warm.circle);
  const onRight = (e: LayoutChangeEvent) => {
    const next = Math.ceil(e.nativeEvent.layout.width);
    setRightWidth((was) => (was === next ? was : next));
  };
  // The capsule is centred on the screen, so it may reach as far as the wider edge leaves it, less a gap on each side.
  const side = Math.max(warm.circle, rightWidth);
  const titleWidth = Math.max(120, Math.min(260, width - 2 * (spacing.lg + side + 8)));
  return (
    <>
      <FloatingTopBar
        testID="chat-top-bar"
        below={below}
        left={<BackCircle state={left} onPress={onBack} onLongPress={left.kind === "rooms" ? onBackLong : undefined} />}
        center={title(titleWidth)}
        right={
          <View onLayout={onRight} style={styles.right}>
            {live}
            <GlassCircle testID="chat-menu" icon="ellipsis-horizontal" label="Room menu" dot={waiting} onPress={() => setOpen(true)} />
          </View>
        }
      />
      <ActionSheet
        visible={open}
        title="This conversation"
        onClose={() => setOpen(false)}
        actions={menu.map((item) => ({ label: item.label, icon: item.icon, onPress: () => onMenu(item.id) }))}
      />
    </>
  );
}

/** The glass back circle: its count of unread messages elsewhere rides at its corner in ink, never in the sun. */
function BackCircle({ state, onPress, onLongPress }: { state: ChatHeaderLeftState; onPress: () => void; onLongPress?: () => void }) {
  const { colors, warm } = useTheme();
  const unread = state.kind === "rooms" ? state.unreadCount : 0;
  return (
    <View style={{ width: warm.circle, height: warm.circle }}>
      <GlassPill interactive style={{ width: warm.circle, height: warm.circle }}>
        <Pressable
          testID="chat-header-rooms-button"
          onPress={onPress}
          onLongPress={onLongPress}
          hitSlop={4}
          accessibilityRole="button"
          accessibilityLabel={state.accessibilityLabel}
          accessibilityHint={state.kind === "rooms" ? "Goes back to your team; a long press opens the channel switcher" : undefined}
          style={({ pressed }) => [styles.fill, pressed && styles.pressed]}
        >
          <Icon name="chevron-back" size={20} color={colors.text} />
        </Pressable>
      </GlassPill>
      {unread > 0 ? (
        <View
          testID="chat-back-unread"
          pointerEvents="none"
          style={[styles.badge, { backgroundColor: colors.text, borderColor: colors.background }]}
        >
          <Text variant="caption" weight="600" style={[styles.badgeText, { color: colors.background }]}>
            {unread > 99 ? "99+" : unread}
          </Text>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  right: { flexDirection: "row", alignItems: "center", gap: 8 },
  fill: { flex: 1, alignItems: "center", justifyContent: "center" },
  pressed: { opacity: 0.6 },
  badge: {
    position: "absolute",
    top: -3,
    right: -5,
    minWidth: 18,
    height: 18,
    borderRadius: 9,
    borderWidth: 1.5,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 4,
  },
  badgeText: { fontSize: 10.5, lineHeight: 13, includeFontPadding: false, textAlign: "center" },
});
