import { useMemo } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { RoomRow } from "@/api";
import { foldedRooms, openRooms, splitAgentRooms } from "@/features/chat/rooms";
import { customEmberName } from "@/features/ember/name";
import { PushRow } from "@/features/settings/PushRow";
import type { RootScreenProps } from "@/navigation/types";
import { usePrefs, useRoomNotificationsStore } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { minTap, useTheme } from "@/theme";
import { Chip, Icon, Loading, Screen, Section, Text, usePullRefresh } from "@/ui";
import { effectiveNotificationMode, isDefaultRoomNotificationPrefs, summarizeRoomNotifications } from "./model";
import { RoomIconBadge } from "./RoomIconBadge";

/** Settings > Notifications: phone push status plus every room with its badge, current mode, and one-tap edit. */
export function NotificationsSettingsScreen({ navigation }: RootScreenProps<"Notifications">) {
  const { colors, spacing } = useTheme();
  const state = useOpenSecondState();
  const pull = usePullRefresh(state.refetch);
  const showAgents = usePrefs((s) => s.showAgents);
  const storeState = useRoomNotificationsStore((s) => s);

  const rooms = state.data?.rooms;
  const agents = state.data?.agents;
  const emberTitle = customEmberName(state.data);

  const orderedRooms = useMemo(() => {
    const all = rooms ?? [];
    const split = splitAgentRooms(all, agents);
    const active = openRooms(split.rooms);
    const agentRooms = showAgents ? split.agents.map((entry) => entry.room) : [];
    const paused = foldedRooms(split.rooms);
    return [...active, ...agentRooms, ...paused];
  }, [agents, rooms, showAgents]);

  if (state.data === undefined && orderedRooms.length === 0) {
    return <Loading label="Loading rooms" />;
  }

  const openRoomSettings = (room: RoomRow, title: string) => {
    navigation.navigate("RoomNotifications", { room: room.id, roomName: title });
  };

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg, paddingBottom: spacing.xl }}>
        <Section title="This phone">
          <PushRow key="push" />
        </Section>

        <Section title="Channels" subtitle="Tap a channel to customize delivery mode, urgency, sound, preview privacy, and custom icon.">
          {orderedRooms.length === 0 ? (
            <View key="empty" style={{ padding: spacing.lg }}>
              <Text tone="secondary">No rooms available yet.</Text>
            </View>
          ) : (
            orderedRooms.map((room) => {
              const title = room.id === 1 && emberTitle ? emberTitle : room.name;
              const prefs = selectRoomNotificationPrefs(storeState, room.id, room.notifications);
              const effectiveMode = effectiveNotificationMode(prefs);
              const muted = effectiveMode === "muted";
              const customized = !isDefaultRoomNotificationPrefs(prefs);
              const summary = summarizeRoomNotifications(prefs);

              return (
                <Pressable
                  key={room.id}
                  onPress={() => openRoomSettings(room, title)}
                  accessibilityRole="button"
                  accessibilityLabel={`${title}, ${summary}`}
                  accessibilityHint="Edit room notification settings"
                  style={({ pressed }) => [
                    styles.row,
                    {
                      gap: spacing.md,
                      paddingHorizontal: spacing.lg,
                      paddingVertical: spacing.md,
                      backgroundColor: pressed ? colors.surfaceRaised : colors.surface,
                    },
                  ]}
                >
                  <RoomIconBadge icon={prefs.icon} roomName={title} roomKey={String(room.id)} size={36} muted={muted} />
                  <View style={styles.textCol}>
                    <View style={[styles.titleRow, { gap: spacing.xs }]}>
                      <Text weight="500" numberOfLines={1} style={styles.shrink}>
                        {title}
                      </Text>
                      {prefs.customTitle && prefs.customTitle !== title ? (
                        <Text variant="caption" tone="tertiary" numberOfLines={1}>
                          · {prefs.customTitle}
                        </Text>
                      ) : null}
                    </View>
                    <Text variant="footnote" tone="secondary" numberOfLines={2}>
                      {summary}
                    </Text>
                  </View>
                  {muted ? (
                    <Chip label="Muted" tone="warning" />
                  ) : effectiveMode === "important" ? (
                    <Chip label="Important" tone="needsYou" />
                  ) : customized ? (
                    <Chip label="Custom" tone="done" />
                  ) : null}
                  <Icon name="chevron-forward" size={18} color={colors.textTertiary} />
                </Pressable>
              );
            })
          )}
        </Section>
      </View>
    </Screen>
  );
}

const styles = StyleSheet.create({
  row: { minHeight: minTap + 8, flexDirection: "row", alignItems: "center" },
  textCol: { flex: 1, gap: 2 },
  titleRow: { flexDirection: "row", alignItems: "center" },
  shrink: { flexShrink: 1 },
});
