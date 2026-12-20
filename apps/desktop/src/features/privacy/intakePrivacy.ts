import type { IntakePrivacyConfig } from "@/api/types.ts";

/** Personal message apps: kept on this computer unless the person says otherwise. */
export const PERSONAL_MESSAGE_SOURCES: readonly string[] = ["whatsapp", "imessage"];

export const EMPTY_INTAKE_PRIVACY: IntakePrivacyConfig = {
  localOnlyChats: [],
  localOnlySources: [],
  localOnlyRooms: [],
  chatRoomOverrides: {},
  sourceRoomOverrides: {},
};

/** The privacy a new computer starts with: personal messages stay here. */
export const DEFAULT_INTAKE_PRIVACY: IntakePrivacyConfig = {
  ...EMPTY_INTAKE_PRIVACY,
  localOnlySources: [...PERSONAL_MESSAGE_SOURCES],
};

/** Source keys compare trimmed and lower-case, the way the server matches them. */
export function sourceKey(raw: string): string {
  return raw.trim().toLowerCase();
}

/** The source keys a connection answers to: its connector, and `connector:account` when it has one. */
export function connectionSourceKeys(connector: string, account?: string | null): string[] {
  const base = sourceKey(connector);
  const acct = account ? sourceKey(account) : "";
  return acct ? [base, `${base}:${acct}`] : [base];
}

/** Fills anything an older or partial reply left out, so the UI never reads `undefined`. */
export function normalizeIntakePrivacy(raw: Partial<IntakePrivacyConfig> | null | undefined): IntakePrivacyConfig {
  const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
  const numbers = (v: unknown): number[] => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : []);
  const map = (v: unknown): Record<string, number> =>
    v && typeof v === "object" && !Array.isArray(v)
      ? Object.fromEntries(Object.entries(v as Record<string, unknown>).filter((e): e is [string, number] => typeof e[1] === "number"))
      : {};
  return {
    localOnlyChats: strings(raw?.localOnlyChats),
    localOnlySources: strings(raw?.localOnlySources),
    localOnlyRooms: numbers(raw?.localOnlyRooms),
    chatRoomOverrides: map(raw?.chatRoomOverrides),
    sourceRoomOverrides: map(raw?.sourceRoomOverrides),
  };
}

/** True when any of `keys` is kept on this computer. */
export function isSourceLocalOnly(config: IntakePrivacyConfig, keys: string | readonly string[]): boolean {
  const wanted = (typeof keys === "string" ? [keys] : keys).map(sourceKey).filter(Boolean);
  return config.localOnlySources.some((entry) => wanted.includes(sourceKey(entry)));
}

/**
 * Turns local-only on or off for one source. Turning it off clears every spelling of the key, so a stale
 * `WhatsApp` entry can't keep it local behind the person's back.
 */
export function withSourceLocalOnly(config: IntakePrivacyConfig, key: string, localOnly: boolean): IntakePrivacyConfig {
  const k = sourceKey(key);
  if (!k) return config;
  const rest = config.localOnlySources.filter((entry) => sourceKey(entry) !== k);
  return { ...config, localOnlySources: localOnly ? [...rest, k].sort() : rest };
}

/** Same as {@link withSourceLocalOnly} for a whole room. */
export function withRoomLocalOnly(config: IntakePrivacyConfig, roomId: number, localOnly: boolean): IntakePrivacyConfig {
  const rest = config.localOnlyRooms.filter((id) => id !== roomId);
  return { ...config, localOnlyRooms: localOnly ? [...rest, roomId].sort((a, b) => a - b) : rest };
}
