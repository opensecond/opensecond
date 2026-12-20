/**
 * `GET/PUT /api/privacy/intake`: what never leaves this computer. A chat, source or room listed here is handled on
 * this computer only: it is never routed to a cloud room or a cloud model.
 */
export interface IntakePrivacyConfig {
  /** Exact chat IDs kept on this computer (e.g. one WhatsApp chat). */
  localOnlyChats: string[];
  /** Transports, sources or accounts kept on this computer (`whatsapp`, `imessage`, `gmail:home`). */
  localOnlySources: string[];
  /** Rooms cleared as local-only destinations. */
  localOnlyRooms: number[];
  /** Chat ID to room ID routing overrides. */
  chatRoomOverrides: Record<string, number>;
  /** Source key to room ID routing overrides. */
  sourceRoomOverrides: Record<string, number>;
}
