import { CastTile, Icon } from "@/design-system/index.ts";
import { useNow } from "@/features/chat/GreetingStrip.tsx";
import { useShellCounts } from "@/features/shell/useShellCounts.ts";
import { greetingFor, waitingThings } from "@/features/shell/waiting.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/**
 * The Lead's warm hello at the top of Work (W3.1): "Good morning, Alex. Most of it is handled." with what waits for your
 * yes on the right. It always shows here (unlike the chat strip), so the page opens with how the day is going.
 */
export function WorkGreeting() {
  const store = useWorkspaceStoreApi();
  const { needsCount } = useShellCounts();
  const ownerName = useWorkspace((s) => s.ownerName)?.trim();
  const previewEvening = useWorkspace((s) => s.previewEvening);
  const now = useNow();
  const waiting = needsCount > 0;
  const hello = previewEvening == null ? greetingFor(now) : previewEvening ? "Good evening" : "Good morning";

  return (
    <div data-testid="work-greeting" className="w3-strip">
      <CastTile role="lead" state={waiting ? "waiting" : "happy"} size={36} radius={11} />
      <h2>
        {hello}
        {ownerName ? `, ${ownerName}.` : "."}{" "}
        <span className="eh-serif-accent">{waiting ? "Most of it is handled." : "All of it is handled."}</span>
      </h2>
      {waiting && (
        <button
          type="button"
          data-testid="work-greeting-waiting"
          className="w3-go"
          onClick={() => store.getState().navigate({ kind: "needs" })}
        >
          <span aria-hidden="true" className="wk-dot sun" />
          {waitingThings(needsCount)}
          <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
}
