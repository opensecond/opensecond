import type { ClientKernel } from "@opensecond/client-kernel";
import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Svg, { Path } from "react-native-svg";
import { PluginSlot } from "@/plugins/PluginSlot";
import { useTheme } from "@/theme";
import { ActionSheet, FloatingTopBar, GlassCircle, GlassPill, Icon, Text } from "@/ui";
import type { ChatHeaderLeftState, ChatMenuItem } from "./chatHeader";
import { ThreadsGlyph } from "./ThreadGlyphs";

/** The circle at the right: the room's Threads with their status, the `# issues` Board/Chat toggle, a custom override toggle, a thread menu, or an empty spacer to keep the capsule centered. */
export type ChatTopBarRight =
  | { kind: "threads"; tone: "waiting" | "working" | "idle"; onPress: () => void }
  | { kind: "issuesToggle"; mode: "board" | "chat"; onPress: () => void }
  | { kind: "custom"; element: ReactNode }
  /** `waiting`: a sun dot, as something behind the menu waits on you. */
  | { kind: "menu"; waiting: boolean }
  | { kind: "none" };

const THREADS_LABEL = { waiting: "Threads, one waits on you", working: "Threads, work going on", idle: "Threads" } as const;

export interface ChatTopBarProps {
  left: ChatHeaderLeftState;
  /** Back: to the thread's parent room, or to your team. */
  onBack: () => void;
  /** A long press on back (outside a thread) opens the channel switcher. */
  onBackLong?: () => void;
  /** The title capsule: the bar keeps it between its edges, whatever they hold. */
  title: ReactNode;
  right: ChatTopBarRight;
  /** The conversation's settings and actions, a sheet opened by the title capsule (inside a thread, by the menu circle). */
  menu: readonly ChatMenuItem[];
  menuOpen: boolean;
  onMenuOpen: (open: boolean) => void;
  onMenu: (id: ChatMenuItem["id"]) => void;
  /** How far under the bar the room pins more (its connection and pinned bars): the veil holds behind them too. */
  below?: number;
  /** Optional context passed to `chat_header_action` extension slot plugins. */
  headerSlotContext?: Readonly<Record<string, unknown>>;
  /** Optional client kernel override for testing. */
  kernel?: ClientKernel;
}

/**
 * The room's floating top bar, as iOS 26 draws it: no bar, and only ever three glass controls. Back at the left, the
 * room's title capsule in the middle, and at the right its Threads, whose glyph wears a dot: amber while a thread waits on
 * you, blue while one works. Inside a thread the right circle is that thread's own menu.
 */
export function ChatTopBar({
  left,
  onBack,
  onBackLong,
  title,
  right,
  menu,
  menuOpen,
  onMenuOpen,
  onMenu,
  below,
  headerSlotContext,
  kernel,
}: ChatTopBarProps) {
  const { colors, warm } = useTheme();
  const rightControl =
    right.kind === "threads" ? (
      <GlassCircle testID="chat-threads" label={THREADS_LABEL[right.tone]} onPress={right.onPress}>
        <ThreadsGlyph tone={right.tone} />
      </GlassCircle>
    ) : right.kind === "issuesToggle" ? (
      <GlassCircle
        testID="issues-view-toggle"
        label={right.mode === "board" ? "Open issues chat" : "Open issues board"}
        onPress={right.onPress}
      >
        {right.mode === "board" ? <Icon name="chatbubble-outline" size={20} color={colors.text} /> : <BoardToggleGlyph />}
      </GlassCircle>
    ) : right.kind === "custom" ? (
      right.element
    ) : right.kind === "menu" ? (
      <GlassCircle testID="chat-menu" icon="ellipsis-horizontal" label="Thread menu" dot={right.waiting} onPress={() => onMenuOpen(true)} />
    ) : (
      <View style={{ width: warm.circle, height: warm.circle }} />
    );
  return (
    <>
      <FloatingTopBar
        testID="chat-top-bar"
        below={below}
        left={<BackCircle state={left} onPress={onBack} onLongPress={left.kind === "rooms" ? onBackLong : undefined} />}
        center={title}
        right={
          <View style={styles.rightCluster}>
            <PluginSlot slot="chat_header_action" kernel={kernel} context={headerSlotContext} inline bare />
            {rightControl}
          </View>
        }
      />
      <ActionSheet
        visible={menuOpen}
        title={left.kind === "threadBack" ? "This thread" : "This conversation"}
        onClose={() => onMenuOpen(false)}
        actions={menu.map((item) => ({
          label: item.label,
          icon: item.icon,
          destructive: item.destructive,
          onPress: () => onMenu(item.id),
        }))}
      />
    </>
  );
}

function BoardToggleGlyph() {
  const { colors } = useTheme();
  return (
    <Svg
      width={20}
      height={20}
      viewBox="0 0 24 24"
      fill="none"
      stroke={colors.text}
      strokeWidth={1.9}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <Path d="M5 5h3.5v14H5zM10.3 5h3.5v9h-3.5zM15.5 5H19v11h-3.5z" />
    </Svg>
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
  fill: { flex: 1, alignItems: "center", justifyContent: "center" },
  rightCluster: { flexDirection: "row", alignItems: "center", gap: 6 },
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
