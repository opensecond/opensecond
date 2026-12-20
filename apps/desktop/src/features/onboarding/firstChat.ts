/**
 * First Chat: set when onboarding finishes on "Start on this computer", so the main room's empty state opens on a
 * conversational welcome with setup chips. Cleared once the person sends a message or dismisses it.
 */
const KEY = "opensecond.firstChat";
/** The AI onboarding connected, shown once at the top of the First Chat instead of a toast over the composer. */
const BRAIN_KEY = "opensecond.firstChat.brain";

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

export function markFirstChat(brain?: string): void {
  const store = storage();
  store?.setItem(KEY, "1");
  if (brain) store?.setItem(BRAIN_KEY, brain);
  else store?.removeItem(BRAIN_KEY);
}

/** The AI onboarding just connected (e.g. "Claude Code"), or null. */
export function firstChatBrain(): string | null {
  return storage()?.getItem(BRAIN_KEY) ?? null;
}

export function clearFirstChat(): void {
  storage()?.removeItem(KEY);
  storage()?.removeItem(BRAIN_KEY);
  storage()?.removeItem(STEPS_KEY);
}

const STEPS_KEY = "opensecond.firstChat.steps";

/** First steps the person has opened from the First Chat checklist. */
export function firstStepsDone(): string[] {
  try {
    const raw: unknown = JSON.parse(storage()?.getItem(STEPS_KEY) ?? "[]");
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

export function markFirstStep(id: string): void {
  const done = new Set(firstStepsDone()).add(id);
  storage()?.setItem(STEPS_KEY, JSON.stringify([...done]));
}
