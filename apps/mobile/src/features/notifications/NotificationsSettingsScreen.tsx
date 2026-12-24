import { useMemo } from "react";
import { StyleSheet, View } from "react-native";
import type { RoomRow } from "@/api";
import { foldedRooms, openRooms, splitAgentRooms } from "@/features/chat/rooms";
import { customEmberName } from "@/features/ember/name";
import { FloatingPage, useFloatingChrome } from "@/features/settings/FloatingPage";
import { PushRow } from "@/features/settings/PushRow";
import type { RootScreenProps } from "@/navigation/types";
import { usePrefs, useRoomNotificationsStore } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { useTheme } from "@/theme";
import { Chip, Loading, Text, usePullRefresh } from "@/ui";
import { SettingsCard, SettingsLabel, SettingsRow } from "@/ui/SettingsCard";
import { effectiveNotificationMode, isDefaultRoomNotificationPrefs, summarizeRoomNotifications } from "./model";
import { RoomIconBadge } from "./RoomIconBadge";

/**
 * Settings > Notifications under the floating chrome: this phone's push in a card of its own, then every channel as a
 * row of a white card (its badge, its name, how it alerts you, Muted / Important / Custom) that opens its own settings.
 */
export function NotificationsSettingsScreen({ navigation }: RootScreenProps<"Notifications">) {
  const { colors } = useTheme();
  useFloatingChrome(navigation);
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
    return <Loading label="Loading channels" />;
  }

  const openRoomSettings = (room: RoomRow, title: string) => {
    navigation.navigate("RoomNotifications", { room: room.id, roomName: title });
  };

  return (
    <FloatingPage testID="notifications" title="Notifications" onBack={navigation.goBack} {...pull}>
      <SettingsLabel>This phone</SettingsLabel>
      <SettingsCard>
        <PushRow key="push" />
      </SettingsCard>

      <SettingsLabel note={orderedRooms.length > 0 ? String(orderedRooms.length) : null}>Channels</SettingsLabel>
      <Text style={[styles.hint, { color: colors.textSecondary }]}>
        Tap a channel to customize delivery mode, urgency, sound, preview privacy, and custom icon.
      </Text>
      <SettingsCard testID="notifications-rooms">
        {orderedRooms.length === 0 ? (
          <View key="empty" style={styles.empty}>
            <Text tone="secondary">No channels available yet.</Text>
          </View>
        ) : (
          orderedRooms.map((room) => {
            const title = room.id === 1 && emberTitle ? emberTitle : room.name;
            const prefs = selectRoomNotificationPrefs(storeState, room.id, room.notifications);
            const effectiveMode = effectiveNotificationMode(prefs);
            const muted = effectiveMode === "muted";
            const customized = !isDefaultRoomNotificationPrefs(prefs);
            const summary = summarizeRoomNotifications(prefs);
            const shownTitle = prefs.customTitle && prefs.customTitle !== title ? `${title} · ${prefs.customTitle}` : title;
            return (
              <SettingsRow
                key={room.id}
                leading={<RoomIconBadge icon={prefs.icon} roomName={title} roomKey={String(room.id)} size={32} muted={muted} />}
                title={shownTitle}
                subtitle={summary}
                meta={
                  muted ? (
                    <Chip label="Muted" tone="warning" />
                  ) : effectiveMode === "important" ? (
                    <Chip label="Important" tone="needsYou" />
                  ) : customized ? (
                    <Chip label="Custom" tone="done" />
                  ) : undefined
                }
                accessibilityLabel={`${title}, ${summary}`}
                accessibilityHint="Edit channel notification settings"
                onPress={() => openRoomSettings(room, title)}
              />
            );
          })
        )}
      </SettingsCard>
    </FloatingPage>
  );
}

const styles = StyleSheet.create({
  hint: { fontSize: 13, lineHeight: 18, paddingHorizontal: 6, marginTop: -2, marginBottom: 8 },
  empty: { padding: 16 },
});
