import { Icon, TeammateAvatar } from "@/design-system/index.ts";
import { useNow } from "@/features/chat/GreetingStrip.tsx";
import { useShellCounts } from "@/features/shell/useShellCounts.ts";
import { greetingFor, waitingThings } from "@/features/shell/waiting.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/**
 * The Lead's warm hello at the top of Work: "Good morning. Most of it is handled." with what waits for your yes on the
 * right. It always shows here (unlike the chat strip), so the page opens with how the day is going.
 */
export function WorkGreeting() {
  const store = useWorkspaceStoreApi();
  const { needsCount } = useShellCounts();
  const now = useNow();
  const waiting = needsCount > 0;

  return (
    <div
      data-testid="work-greeting"
      className="flex flex-wrap items-center gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[linear-gradient(90deg,var(--eh-sun-soft),transparent)] px-4 py-3"
    >
      <TeammateAvatar role="lead" state={waiting ? "waiting" : "happy"} size={32} decorative />
      <p className="min-w-0 flex-1 text-lead text-[var(--eh-text)]">
        <span className="font-semibold">{greetingFor(now)}.</span>{" "}
        <span className="eh-serif-accent text-[var(--eh-text-muted)]">{waiting ? "Most of it is handled." : "All of it is handled."}</span>
      </p>
      {waiting && (
        <button
          type="button"
          data-testid="work-greeting-waiting"
          onClick={() => store.getState().navigate({ kind: "needs" })}
          className="flex shrink-0 items-center gap-2 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3.5 py-1.5 text-list font-medium text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          <span aria-hidden="true" className="h-2 w-2 rounded-full bg-[var(--eh-sun)]" />
          {waitingThings(needsCount)}
          <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
}
