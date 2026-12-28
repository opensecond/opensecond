export interface DesktopToastInput {
  readonly title: string;
  readonly description?: string;
  readonly tone?: "info" | "success" | "warn" | "danger";
  readonly durationMs?: number;
}

export type DesktopToastSink = (input: DesktopToastInput) => void;

let activeSink: DesktopToastSink | null = null;

/** Registers the active Desktop toast sink and returns an unregister callback that only clears if still active. */
export function registerDesktopToastSink(sink: DesktopToastSink): () => void {
  activeSink = sink;
  return () => {
    if (activeSink === sink) activeSink = null;
  };
}

/** Dispatches a toast notification to the active Desktop sink, or safely no-ops when none is registered. */
export function emitDesktopToast(input: DesktopToastInput): void {
  activeSink?.(input);
}
