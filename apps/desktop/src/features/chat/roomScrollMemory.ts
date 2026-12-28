import type { ChatMsg } from "@/api/types.ts";

export const MAX_SCROLL_MEMORY_ROOMS = 100;

export interface RoomScrollPosition {
  scrollTop: number;
  atBottom: boolean;
}

export interface RoomUnreadDivider {
  firstUnreadMessageId: number;
  count: number;
}

export interface RoomScrollRecord {
  scroll: RoomScrollPosition | null;
  unread: RoomUnreadDivider | null;
}

/** Finds the first unread non-mine, non-event message ID and count when entering a room with unread messages. */
export function computeUnreadDivider(messages: readonly ChatMsg[], unreadCount: number): RoomUnreadDivider | null {
  if (!Number.isFinite(unreadCount) || unreadCount <= 0 || messages.length === 0) return null;
  const candidates = messages.filter((m) => !m.mine && !m.event);
  if (candidates.length === 0) return null;
  const count = Math.floor(unreadCount);
  const first = candidates[Math.max(0, candidates.length - count)]!;
  return { firstUnreadMessageId: first.id, count };
}

/** Formats the inline unread divider label with proper singular/plural wording. */
export function formatUnreadDividerLabel(count: number): string {
  return count === 1 ? "1 unread message" : `${count} unread messages`;
}

/** Bounded LRU tracking per-room scroll offset and entering unread divider boundary. */
export class RoomScrollMemory {
  private readonly maxRooms: number;
  private readonly entries = new Map<number, RoomScrollRecord>();

  constructor(maxRooms = MAX_SCROLL_MEMORY_ROOMS) {
    this.maxRooms = Math.max(1, Math.floor(maxRooms));
  }

  get size(): number {
    return this.entries.size;
  }

  private touch(roomId: number, record: RoomScrollRecord): void {
    this.entries.delete(roomId);
    this.entries.set(roomId, record);
    while (this.entries.size > this.maxRooms) {
      const oldest = this.entries.keys().next().value;
      if (oldest === undefined) break;
      this.entries.delete(oldest);
    }
  }

  get(roomId: number): RoomScrollRecord | null {
    const existing = this.entries.get(roomId);
    if (!existing) return null;
    this.touch(roomId, existing);
    return existing;
  }

  getScroll(roomId: number): RoomScrollPosition | null {
    return this.get(roomId)?.scroll ?? null;
  }

  setScroll(roomId: number, scroll: RoomScrollPosition): void {
    if (!Number.isFinite(roomId)) return;
    const prev = this.entries.get(roomId);
    const safeTop = Number.isFinite(scroll.scrollTop) ? Math.max(0, scroll.scrollTop) : 0;
    this.touch(roomId, { scroll: { scrollTop: safeTop, atBottom: scroll.atBottom }, unread: prev?.unread ?? null });
  }

  getUnread(roomId: number): RoomUnreadDivider | null {
    return this.get(roomId)?.unread ?? null;
  }

  setUnread(roomId: number, unread: RoomUnreadDivider | null): void {
    if (!Number.isFinite(roomId)) return;
    const prev = this.entries.get(roomId);
    if (!unread && !prev?.scroll) {
      this.entries.delete(roomId);
      return;
    }
    this.touch(roomId, { scroll: prev?.scroll ?? null, unread });
  }

  clearUnread(roomId: number): void {
    this.setUnread(roomId, null);
  }

  delete(roomId: number): void {
    this.entries.delete(roomId);
  }

  clear(): void {
    this.entries.clear();
  }
}

const memoryByStore = new WeakMap<object, RoomScrollMemory>();

/** Returns the per-store bounded LRU scroll memory so state stays isolated per workspace store instance. */
export function getRoomScrollMemory(store: object): RoomScrollMemory {
  let mem = memoryByStore.get(store);
  if (!mem) {
    mem = new RoomScrollMemory();
    memoryByStore.set(store, mem);
  }
  return mem;
}

/** Clears per-room scroll and unread divider memory associated with `store`. */
export function clearRoomScrollMemory(store: object): void {
  memoryByStore.get(store)?.clear();
}
