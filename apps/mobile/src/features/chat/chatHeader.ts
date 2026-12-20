import type { RoomRow, ThreadMeta } from "@/api";

export type ChatHeaderLeftState =
  | {
      kind: "threadBack";
      label: string;
      accessibilityLabel: string;
    }
  | {
      kind: "rooms";
      label: "Team";
      unreadCount: number;
      accessibilityLabel: string;
    };

/** Total unread messages in top-level rooms other than the one currently open. */
export function countUnreadOtherRooms(rooms: readonly RoomRow[] | null | undefined, currentRoom: number): number {
  if (!rooms || rooms.length === 0) return 0;
  let total = 0;
  for (const room of rooms) {
    if (room.id === currentRoom || room.parent != null) continue;
    if (room.unread > 0) total += room.unread;
  }
  return total;
}

/** Left header button model: returns back-to-parent inside a task thread, or the button back to your team everywhere else. */
export function chatHeaderLeftState(thread: ThreadMeta | null, unreadOtherRooms: number): ChatHeaderLeftState {
  if (thread) {
    return {
      kind: "threadBack",
      label: thread.parentName,
      accessibilityLabel: `Back to ${thread.parentName}`,
    };
  }
  const unreadCount = Math.max(0, unreadOtherRooms);
  return {
    kind: "rooms",
    label: "Team",
    unreadCount,
    accessibilityLabel: unreadCount > 0 ? `Back to your team, ${unreadCount} unread` : "Back to your team",
  };
}
