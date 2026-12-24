import { useState } from "react";
import { Badge, Button, Card, CardBody, IconButton, useToast, Icon } from "@/design-system/index.ts";
import {
  DEFAULT_ROOM_NOTIFICATION_PREFS,
  effectiveNotificationMode,
  formatMuteRemaining,
  isDefaultRoomNotificationPrefs,
  normalizeRoomNotificationPrefs,
  notificationModeLabel,
  notificationPreviewLabel,
  notificationPriorityLabel,
  notificationSoundLabel,
} from "@/state/roomNotifications.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { RoomIconBadge } from "./RoomIconBadge.tsx";
import { RoomNotificationModal } from "./RoomNotificationModal.tsx";

/** Per-room notifications overview card embedded inside Settings > Privacy & Notifications. */
export function RoomNotificationsOverviewCard() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);

  const [editingRoomId, setEditingRoomId] = useState<number | null>(null);
  const [togglingRoomId, setTogglingRoomId] = useState<number | null>(null);

  const rooms = (state?.rooms ?? []).filter((r) => r.status !== "archived");

  const prefsForRoom = (roomId: number, rowPrefs?: (typeof rooms)[number]["notifications"]) =>
    normalizeRoomNotificationPrefs(roomNotificationsByRoom[roomId] ?? rowPrefs ?? DEFAULT_ROOM_NOTIFICATION_PREFS);

  const customizedCount = rooms.filter((r) => !isDefaultRoomNotificationPrefs(prefsForRoom(r.id, r.notifications))).length;

  const handleToggleQuickMute = async (roomId: number, roomName: string, currentlyMuted: boolean) => {
    setTogglingRoomId(roomId);
    try {
      if (currentlyMuted) {
        await store.getState().updateRoomNotifications(roomId, { mode: "all", mutedUntil: null });
        pushToast({ title: `Unmuted ${roomName}`, tone: "info" });
      } else {
        const oneHourLater = Math.floor(Date.now() / 1000) + 3_600;
        await store.getState().updateRoomNotifications(roomId, { mode: "muted", mutedUntil: oneHourLater });
        pushToast({ title: `Muted ${roomName} for 1 hour`, tone: "info" });
      }
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Failed to update mute state", tone: "danger" });
    } finally {
      setTogglingRoomId(null);
    }
  };

  return (
    <>
      <Card data-testid="settings-room-notifications-card">
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="bell-ring" className="h-4 w-4 text-[var(--eh-text)]" />
              <span>Per-Channel Notification Rules</span>
            </div>
            <Badge tone={customizedCount > 0 ? "accent" : "neutral"} variant="soft">
              {customizedCount > 0 ? `${customizedCount} customized` : `${rooms.length} rooms`}
            </Badge>
          </div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Override delivery mode, alert urgency, sound, banner preview, and custom room icons per room.
          </p>

          {rooms.length === 0 ? (
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
              No active rooms loaded yet.
            </div>
          ) : (
            <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)] rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)]">
              {rooms.map((room) => {
                const prefs = prefsForRoom(room.id, room.notifications);
                const effMode = effectiveNotificationMode(prefs);
                const isMuted = effMode === "muted";
                const muteLabel = formatMuteRemaining(prefs);

                return (
                  <div
                    key={room.id}
                    data-testid={`room-notif-row-${room.id}`}
                    className="flex flex-wrap items-center justify-between gap-3 px-3 py-2.5"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <RoomIconBadge icon={prefs.icon} roomName={room.name} size="sm" />
                      <div className="flex min-w-0 flex-col">
                        <span className="truncate text-list font-medium text-[var(--eh-text)]">{room.name}</span>
                        {prefs.customTitle && (
                          <span className="truncate text-caption text-[var(--eh-text-muted)]">Banner title: {prefs.customTitle}</span>
                        )}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      <Badge
                        tone={isMuted ? "warn" : effMode === "important" ? "accent" : "neutral"}
                        variant="soft"
                        icon={
                          isMuted ? (
                            <Icon name="bell-off" className="h-3 w-3" />
                          ) : effMode === "important" ? (
                            <Icon name="bell-ring" className="h-3 w-3" />
                          ) : (
                            <Icon name="bell" className="h-3 w-3" />
                          )
                        }
                      >
                        {isMuted && muteLabel ? `Muted · ${muteLabel}` : notificationModeLabel(effMode)}
                      </Badge>

                      {prefs.sound !== "default" && (
                        <Badge tone="neutral" variant="outline">
                          {notificationSoundLabel(prefs.sound ?? "default")}
                        </Badge>
                      )}
                      {prefs.priority !== "normal" && (
                        <Badge tone={prefs.priority === "time_sensitive" ? "danger" : "neutral"} variant="outline">
                          {notificationPriorityLabel(prefs.priority ?? "normal")}
                        </Badge>
                      )}
                      {prefs.preview !== "full" && (
                        <Badge tone="neutral" variant="outline">
                          {notificationPreviewLabel(prefs.preview ?? "full")}
                        </Badge>
                      )}

                      <IconButton
                        size="sm"
                        variant="ghost"
                        data-testid={`room-notif-quick-mute-${room.id}`}
                        aria-label={isMuted ? `Unmute ${room.name}` : `Mute ${room.name} for 1 hour`}
                        tooltip={isMuted ? "Unmute channel" : "Mute for 1 hour"}
                        disabled={togglingRoomId === room.id}
                        onClick={() => {
                          handleToggleQuickMute(room.id, room.name, isMuted).catch(() => undefined);
                        }}
                        icon={isMuted ? <Icon name="bell" className="h-3.5 w-3.5" /> : <Icon name="bell-off" className="h-3.5 w-3.5" />}
                      />

                      <Button
                        size="sm"
                        variant="secondary"
                        data-testid={`room-notif-edit-${room.id}`}
                        onClick={() => setEditingRoomId(room.id)}
                        iconLeft={<Icon name="sliders" className="h-3 w-3" />}
                      >
                        Edit
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </CardBody>
      </Card>

      <RoomNotificationModal
        roomId={editingRoomId}
        open={editingRoomId !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setEditingRoomId(null);
        }}
      />
    </>
  );
}
