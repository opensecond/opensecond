import { LivingEmberMark, cn } from "@/design-system/index.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";

export interface AgentEmblemProps {
  /** The Agent's id (`main` for the person's assistant). */
  id: string;
  /** Its name, for its initial. */
  name: string;
  size?: number;
  /** It is running a live turn now: a thin neutral ring breathes around it (still under reduced motion). */
  active?: boolean;
  /** The ground it sits on, so the ring's gap reads (defaults to the surface). */
  className?: string;
}

/** An Agent's compact monochrome emblem: the assistant's mark, or another Agent's initial on a quiet disc. */
export function AgentEmblem({ id, name, size = 18, active = false, className }: AgentEmblemProps) {
  const initial = name.trim().slice(0, 1).toUpperCase() || "A";
  return (
    <span
      data-testid={`agent-emblem-${id}`}
      data-active={active ? "true" : undefined}
      style={{ width: size, height: size }}
      className={cn("relative inline-flex shrink-0 items-center justify-center", className)}
    >
      {active && (
        <span aria-hidden="true" data-slot="agent-ring" className="eh-agent-ring pointer-events-none absolute -inset-[3px] rounded-full" />
      )}
      {id === MAIN_AGENT_ID ? (
        <LivingEmberMark size={size} state="idle" />
      ) : (
        <span
          aria-hidden="true"
          style={{ width: size, height: size, fontSize: Math.max(9, Math.round(size * 0.5)) }}
          className="inline-flex items-center justify-center rounded-full bg-[var(--eh-control-fill)] leading-none font-semibold text-[var(--eh-text-secondary)]"
        >
          {initial}
        </span>
      )}
    </span>
  );
}
