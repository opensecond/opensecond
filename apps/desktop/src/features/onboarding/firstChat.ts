/**
 * First Chat: set when onboarding finishes on "Start on this computer", so the main room's empty state opens on a
 * conversational welcome with setup chips. Cleared once the person sends a message or dismisses it.
 */
const KEY = "opensecond.firstChat";

function storage(): Storage | null {
  try {
    return typeof window !== "undefined" ? window.localStorage : null;
  } catch {
    return null;
  }
}

export function isFirstChat(): boolean {
  return storage()?.getItem(KEY) === "1";
}

export function markFirstChat(): void {
  storage()?.setItem(KEY, "1");
}

export function clearFirstChat(): void {
  storage()?.removeItem(KEY);
}
