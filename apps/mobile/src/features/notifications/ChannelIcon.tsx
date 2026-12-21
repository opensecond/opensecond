import { StyleSheet, View } from "react-native";
import type { RoomNotificationIcon } from "@/api";
import { useTheme } from "@/theme";
import { RoomIconBadge } from "./RoomIconBadge";

export interface ChannelIconProps {
  /** The room's id: its default emblem's shape and colour come from it, the same on every device. */
  room: number;
  name: string;
  /** The icon you set on it (null: its default emblem). */
  icon?: RoomNotificationIcon | null;
  /** Someone works in it now: a blue dot at its shoulder, as a teammate's face wears it. */
  working?: boolean;
  size?: number;
}

/**
 * A channel where a teammate would show a face (Home's rows, the chat's title): its own icon, never one of its bots, so
 * two channels with the same bot don't look alike. Decoration: the channel's name beside it says which one it is.
 */
export function ChannelIcon({ room, name, icon, working = false, size = 50 }: ChannelIconProps) {
  const { colors, warm } = useTheme();
  const dot = Math.round(size * 0.22);
  return (
    <View style={[styles.box, { width: size, height: size }]}>
      <RoomIconBadge
        icon={icon}
        roomName={name}
        roomKey={String(room)}
        size={icon && icon.kind !== "geometry" ? Math.round(size * 0.8) : size}
      />
      {working ? (
        <View
          testID="channel-working-dot"
          style={[
            styles.dot,
            {
              width: dot,
              height: dot,
              borderRadius: dot / 2,
              borderWidth: dot / 6,
              backgroundColor: warm.work,
              borderColor: colors.background,
            },
          ]}
        />
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  box: { alignItems: "center", justifyContent: "center" },
  dot: { position: "absolute", top: 0, right: 0 },
});
