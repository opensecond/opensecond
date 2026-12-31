import AsyncStorage from "@react-native-async-storage/async-storage";
import { parseNewThreadDraftPrefs, serializeNewThreadDraftPrefs, type NewThreadDraftPrefs } from "@opensecond/client-sync/modelPicker";

export const NEW_THREAD_DRAFT_PREFS_KEY = "opensecond.newThreadDraftPrefs";

export type { NewThreadDraftPrefs };

/** Derives a compact thread title from the first non-empty line of the opening message. */
export function deriveNewThreadTitle(text: string, maxLen = 60): string {
  const firstNonEmpty = text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0);
  if (!firstNonEmpty) return "New thread";
  return firstNonEmpty.length > maxLen ? firstNonEmpty.slice(0, maxLen).trim() : firstNonEmpty;
}

/** Loads persisted draft thread preferences (project, device, worktree). */
export async function loadNewThreadDraftPrefs(): Promise<NewThreadDraftPrefs> {
  try {
    const raw = await AsyncStorage.getItem(NEW_THREAD_DRAFT_PREFS_KEY);
    return parseNewThreadDraftPrefs(raw);
  } catch {
    return parseNewThreadDraftPrefs(null);
  }
}

/** Persists draft thread preferences (project, device, worktree). */
export async function saveNewThreadDraftPrefs(prefs: NewThreadDraftPrefs): Promise<void> {
  try {
    await AsyncStorage.setItem(NEW_THREAD_DRAFT_PREFS_KEY, serializeNewThreadDraftPrefs(prefs));
  } catch {
    // Ignore storage write failures for non-critical draft defaults.
  }
}

/** Returns the last path segment for display in the compact project pill. */
export function projectLabelFromPath(projectPath: string | null | undefined, knownName?: string | null): string | null {
  if (knownName && knownName.trim().length > 0) return knownName.trim();
  if (!projectPath || projectPath.trim().length === 0) return null;
  const cleaned = projectPath.trim().replace(/[\\/]+$/, "");
  const parts = cleaned.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? cleaned;
}
