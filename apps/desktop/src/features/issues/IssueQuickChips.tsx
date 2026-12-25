import type { AgentRow } from "@/api/types.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";

/** Quick-ask chips shown above the composer inside `# issues`. */
export function issueQuickChips(agents: readonly AgentRow[] | null | undefined): string[] {
  const first = (agents ?? []).find((a) => a.id !== MAIN_AGENT_ID && a.enabled);
  const chips = ["What is open?", "What needs me?", "What shipped?"];
  if (first) chips.push(`What is ${first.name} on?`);
  return chips;
}

/** Compact suggestion pills rendered directly above the composer inside `# issues`. */
export function IssueQuickChips({
  agents,
  onSelect,
}: {
  agents: readonly AgentRow[] | null | undefined;
  onSelect: (prompt: string) => void;
}) {
  const chips = issueQuickChips(agents);
  return (
    <div
      data-testid="issues-quick-chips"
      role="group"
      aria-label="Quick issue questions"
      className="mx-auto flex w-full max-w-column flex-wrap gap-2 px-4 pb-2.5"
    >
      {chips.map((chip, idx) => (
        <button
          key={chip}
          type="button"
          data-testid={`issues-quick-chip-${idx}`}
          onClick={() => onSelect(chip)}
          className="inline-flex h-[30px] items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-3 text-list font-semibold whitespace-nowrap text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          {chip}
        </button>
      ))}
    </div>
  );
}
