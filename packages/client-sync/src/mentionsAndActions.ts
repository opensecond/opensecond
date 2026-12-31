export interface MemoryAttributionItem {
  roomId?: number | null;
  label: string;
  memoryId?: string | null;
  snippet?: string | null;
}

export interface ActionPromptButtonData {
  id: string;
  label: string;
  style?: "primary" | "secondary" | "danger" | (string & {}) | null;
  replyText?: string | null;
}

export interface ActionPromptBlockData {
  kind: "action_prompt";
  prompt: string;
  actions: readonly ActionPromptButtonData[];
  resolvedActionId?: string | null;
  resolvedLabel?: string | null;
}

export interface SpawnedThreadBlockData {
  kind: "spawned_thread";
  threadId: number;
  title: string;
  status: string;
  agentId?: string | null;
  agentName?: string | null;
  summary?: string | null;
}

export interface BotHatchedBlockData {
  kind: "bot_hatched";
  agentId: string;
  name: string;
  avatar?: string | null;
  accent?: string | null;
  purpose: string;
  dmRoomId?: number | null;
  suggestedConnector?: string | null;
}

export interface HatchAgentPayload {
  prompt: string;
  spaceId?: number;
  roomId?: number;
}

export interface MoveThreadDevicePayload {
  device: string;
  cwd?: string;
  branch?: string;
  worktree?: boolean;
  note?: string;
}

export interface ResolveActionPromptPayload {
  label?: string;
  note?: string;
}

export interface CompactMentionCandidate {
  id: string;
  name: string;
  handle?: string | null;
  role?: string | null;
  avatar?: string | null;
  accent?: string | null;
  isMain?: boolean;
}

export interface CompactMentionListResult<T extends CompactMentionCandidate = CompactMentionCandidate> {
  items: readonly T[];
  totalCount: number;
  showNewBotFooter: boolean;
}

export const HATCH_SUGGESTION_CHIPS: readonly string[] = [
  "Watch my Stripe account and alert me on churn",
  "Review open PRs every morning and flag risks",
  "Summarize urgent inbox threads and calendar conflicts",
];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readNonEmptyString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function readOptionalNullableString(value: unknown): string | null | undefined {
  if (value === undefined) return undefined;
  if (value === null) return null;
  return typeof value === "string" ? value : undefined;
}

function readOptionalNullablePositiveInt(value: unknown): number | null | undefined {
  if (value === undefined) return undefined;
  if (value === null) return null;
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : undefined;
}

function unwrapBlock(raw: unknown, expectedKind: string): Record<string, unknown> | null {
  if (!isRecord(raw)) return null;
  if (raw.kind !== expectedKind) return null;
  if ("payload" in raw && raw.payload !== undefined) {
    return isRecord(raw.payload) ? raw.payload : null;
  }
  return raw;
}

function normalizeHandle(handle: string | null | undefined): string {
  if (!handle) return "";
  return handle.trim().replace(/^@+/, "").toLowerCase();
}

function isMainCandidate(candidate: CompactMentionCandidate): boolean {
  return candidate.isMain === true || candidate.id.trim().toLowerCase() === "main";
}

function matchesCandidate(candidate: CompactMentionCandidate, normalizedQuery: string): boolean {
  if (normalizedQuery.length === 0) return true;
  const nameLower = candidate.name.trim().toLowerCase();
  const idLower = candidate.id.trim().toLowerCase();
  const handleLower = normalizeHandle(candidate.handle);
  return nameLower.includes(normalizedQuery) || idLower.includes(normalizedQuery) || handleLower.includes(normalizedQuery);
}

function isPrefixMatch(candidate: CompactMentionCandidate, normalizedQuery: string): boolean {
  if (normalizedQuery.length === 0) return false;
  const nameLower = candidate.name.trim().toLowerCase();
  const handleLower = normalizeHandle(candidate.handle);
  return nameLower.startsWith(normalizedQuery) || (handleLower.length > 0 && handleLower.startsWith(normalizedQuery));
}

/**
 * Formats a compact one-line memory attribution label from recalled sources.
 * Filters out blank labels; returns null when no valid labels remain.
 */
export function formatMemoryAttributionLine(items: readonly MemoryAttributionItem[] | null | undefined): string | null {
  if (!items || items.length === 0) return null;
  const validLabels: string[] = [];
  for (const item of items) {
    const label = readNonEmptyString(item.label);
    if (label !== null) validLabels.push(label);
  }
  const first = validLabels[0];
  if (first === undefined) return null;
  if (validLabels.length === 1) return `Remembered from ${first}`;
  return `Remembered from ${first} +${validLabels.length - 1}`;
}

/**
 * Filters and ranks compact @-mention candidates with no artificial item cap.
 * Prioritizes the main assistant handback when a specialist speaker is sticky on the thread,
 * then prefix matches on name or handle, then alphabetical order by name.
 */
export function filterCompactMentions<T extends CompactMentionCandidate>(
  candidates: readonly T[],
  query: string,
  options?: { activeSpeakerAgentId?: string | null },
): CompactMentionListResult<T> {
  const normalizedQuery = query.trim().replace(/^@+/, "").toLowerCase();
  const activeSpeaker = options?.activeSpeakerAgentId?.trim().toLowerCase() ?? "";
  const prioritizeMainHandback = activeSpeaker.length > 0 && activeSpeaker !== "main";

  const matched = candidates.filter((candidate) => matchesCandidate(candidate, normalizedQuery));

  const items = [...matched].sort((a, b) => {
    if (prioritizeMainHandback) {
      const aMain = isMainCandidate(a) ? 0 : 1;
      const bMain = isMainCandidate(b) ? 0 : 1;
      if (aMain !== bMain) return aMain - bMain;
    }

    if (normalizedQuery.length > 0) {
      const aPrefix = isPrefixMatch(a, normalizedQuery) ? 0 : 1;
      const bPrefix = isPrefixMatch(b, normalizedQuery) ? 0 : 1;
      if (aPrefix !== bPrefix) return aPrefix - bPrefix;
    }

    const byName = a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
    if (byName !== 0) return byName;
    return a.id.localeCompare(b.id, undefined, { sensitivity: "base" });
  });

  return {
    items,
    totalCount: items.length,
    showNewBotFooter: true,
  };
}

/** Safely normalizes a raw flat or `{ kind, payload }` `action_prompt` message block. */
export function parseActionPromptBlock(raw: unknown): ActionPromptBlockData | null {
  const obj = unwrapBlock(raw, "action_prompt");
  if (!obj) return null;

  const prompt = readNonEmptyString(obj.prompt);
  if (!prompt || !Array.isArray(obj.actions)) return null;

  const actions: ActionPromptButtonData[] = [];
  for (const entry of obj.actions) {
    if (!isRecord(entry)) continue;
    const id = readNonEmptyString(entry.id);
    const label = readNonEmptyString(entry.label);
    if (!id || !label) continue;

    const button: ActionPromptButtonData = { id, label };
    const style = readOptionalNullableString(entry.style);
    if (style !== undefined) button.style = style;
    const replyText = readOptionalNullableString(entry.replyText);
    if (replyText !== undefined) button.replyText = replyText;
    actions.push(button);
  }

  if (actions.length === 0) return null;

  const result: ActionPromptBlockData = {
    kind: "action_prompt",
    prompt,
    actions,
  };
  const resolvedActionId = readOptionalNullableString(obj.resolvedActionId);
  if (resolvedActionId !== undefined) result.resolvedActionId = resolvedActionId;
  const resolvedLabel = readOptionalNullableString(obj.resolvedLabel);
  if (resolvedLabel !== undefined) result.resolvedLabel = resolvedLabel;
  return result;
}

/** Safely normalizes a raw flat or `{ kind, payload }` `spawned_thread` message block. */
export function parseSpawnedThreadBlock(raw: unknown): SpawnedThreadBlockData | null {
  const obj = unwrapBlock(raw, "spawned_thread");
  if (!obj) return null;

  const threadId = readOptionalNullablePositiveInt(obj.threadId);
  const title = readNonEmptyString(obj.title);
  const status = readNonEmptyString(obj.status);
  if (typeof threadId !== "number" || !title || !status) return null;

  const result: SpawnedThreadBlockData = {
    kind: "spawned_thread",
    threadId,
    title,
    status,
  };
  const agentId = readOptionalNullableString(obj.agentId);
  if (agentId !== undefined) result.agentId = agentId;
  const agentName = readOptionalNullableString(obj.agentName);
  if (agentName !== undefined) result.agentName = agentName;
  const summary = readOptionalNullableString(obj.summary);
  if (summary !== undefined) result.summary = summary;
  return result;
}

/** Safely normalizes a raw flat or `{ kind, payload }` `bot_hatched` message block. */
export function parseBotHatchedBlock(raw: unknown): BotHatchedBlockData | null {
  const obj = unwrapBlock(raw, "bot_hatched");
  if (!obj) return null;

  const agentId = readNonEmptyString(obj.agentId);
  const name = readNonEmptyString(obj.name);
  const purpose = readNonEmptyString(obj.purpose);
  if (!agentId || !name || !purpose) return null;

  const result: BotHatchedBlockData = {
    kind: "bot_hatched",
    agentId,
    name,
    purpose,
  };
  const avatar = readOptionalNullableString(obj.avatar);
  if (avatar !== undefined) result.avatar = avatar;
  const accent = readOptionalNullableString(obj.accent);
  if (accent !== undefined) result.accent = accent;
  const dmRoomId = readOptionalNullablePositiveInt(obj.dmRoomId);
  if (dmRoomId !== undefined) result.dmRoomId = dmRoomId;
  const suggestedConnector = readOptionalNullableString(obj.suggestedConnector);
  if (suggestedConnector !== undefined) result.suggestedConnector = suggestedConnector;
  return result;
}

/** Safely normalizes raw memory attribution entries, dropping malformed or blank items. */
export function parseMemoryAttributions(raw: unknown): MemoryAttributionItem[] {
  if (!Array.isArray(raw)) return [];
  const items: MemoryAttributionItem[] = [];
  for (const entry of raw) {
    if (!isRecord(entry)) continue;
    const label = readNonEmptyString(entry.label);
    if (!label) continue;

    const item: MemoryAttributionItem = { label };
    const roomId = readOptionalNullablePositiveInt(entry.roomId);
    if (roomId !== undefined) item.roomId = roomId;
    const memoryId = readOptionalNullableString(entry.memoryId);
    if (memoryId !== undefined) item.memoryId = memoryId;
    const snippet = readOptionalNullableString(entry.snippet);
    if (snippet !== undefined) item.snippet = snippet;
    items.push(item);
  }
  return items;
}
