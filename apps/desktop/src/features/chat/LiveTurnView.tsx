import { useEffect, useMemo, useRef, useState } from "react";
import type { Live, LiveActivityGroup } from "@/api/types.ts";
import { LIVE_STEP_KIND } from "@/api/wire.ts";
import { Markdown, cn, useTheme, Icon } from "@/design-system/index.ts";
import { CHAT_PROSE, helperIdentity, helperStatusWord, phaseWord } from "./agent/agentSurfaces.ts";
import { AgentEmblem } from "./agent/AgentEmblem.tsx";
import type { LiveAgentLabel } from "./agent/liveAgents.ts";
import { HelperChip, PhaseWord } from "./agent/ThreadMarks.tsx";
import { TextPacer } from "./pacer.ts";

export interface LiveTurnViewProps {
  live: Live;
  /** Whose turn it is: its emblem and name lead the phase word (`Research Analyst · Reading files`). */
  agent?: LiveAgentLabel | null;
  onOpenLink: (href: string) => void;
  resolveTaskTitle?: (taskId: number) => string | undefined;
}

function groupIcon(kind: LiveActivityGroup["kind"]) {
  switch (kind) {
    case "read":
    case "edit":
      return <Icon name="file-text" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
    case "search":
      return <Icon name="search" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
    case "run":
      return <Icon name="terminal" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
    case "web":
      return <Icon name="globe" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
    case "subagent":
      return <Icon name="bot" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
    default:
      return <Icon name="wrench" className="h-3.5 w-3.5 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
  }
}

/** The working turn: one phase word, helper chips, an optional step trail, and the frame-paced reply stream. */
export function LiveTurnView({ live, agent, onOpenLink, resolveTaskTitle }: LiveTurnViewProps) {
  const { reducedMotion } = useTheme();
  const [trailOpen, setTrailOpen] = useState(false);
  const pacerRef = useRef<TextPacer | null>(null);
  if (!pacerRef.current) pacerRef.current = new TextPacer();

  const [revealedText, setRevealedText] = useState(() => {
    pacerRef.current!.sync(live.turn ?? null, live.text, reducedMotion);
    return pacerRef.current!.visible();
  });

  useEffect(() => {
    const pacer = pacerRef.current!;
    pacer.sync(live.turn ?? null, live.text, reducedMotion);
    setRevealedText(pacer.visible());
    if (reducedMotion || !pacer.isCatchingUp()) return undefined;

    let rafId = 0;
    const stepFrame = (ts: number) => {
      const changed = pacer.tick(ts, reducedMotion);
      if (changed) setRevealedText(pacer.visible());
      if (pacer.isCatchingUp()) {
        rafId = requestAnimationFrame(stepFrame);
      }
    };
    rafId = requestAnimationFrame(stepFrame);
    return () => cancelAnimationFrame(rafId);
  }, [live.turn, live.text, reducedMotion]);

  const label = phaseWord(live);
  const visibleSteps = useMemo(() => (live.steps ?? []).filter((s) => s.kind !== LIVE_STEP_KIND.thinking), [live.steps]);
  const groups = live.groups ?? [];
  const subagents = live.subagents ?? [];
  const hasDetails = Boolean(live.thinking?.trim()) || groups.length > 0 || visibleSteps.length > 0;
  const detailCount = groups.length > 0 ? groups.length : visibleSteps.length;

  return (
    <div data-testid="live-turn-spine" data-agent={agent?.id} className="flex w-full flex-col gap-3">
      {/* One shimmering phase word beside the quiet live mark (or whose turn it is); no timer while working. */}
      <div className="flex items-center gap-2">
        <PhaseWord
          label={label}
          testId="live-turn-phase"
          className="min-w-0 flex-1"
          lead={
            agent ? (
              <span data-testid="live-turn-agent" className="inline-flex min-w-0 shrink-0 items-center gap-[8px]">
                <AgentEmblem id={agent.id} name={agent.name} size={18} active />
                <span className="max-w-[16rem] truncate text-chat font-medium text-[var(--eh-text-secondary)]">{agent.name}</span>
                <span aria-hidden="true" className="text-chat text-[var(--eh-text-faint)]">
                  ·
                </span>
              </span>
            ) : undefined
          }
        />
        {hasDetails && (
          <button
            type="button"
            onClick={() => setTrailOpen((v) => !v)}
            aria-expanded={trailOpen}
            aria-label={`${trailOpen ? "Hide" : "Show"} ${detailCount} ${detailCount === 1 ? "step" : "steps"}`}
            className="inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-caption text-[var(--eh-text-tertiary)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text-primary)]"
          >
            <span className="tabular-nums">{detailCount}</span>
            <Icon name="chevron-down" className={cn("h-3 w-3 transition-transform duration-200", trailOpen && "rotate-180")} />
          </button>
        )}
      </div>

      {/* Helpers: hue disc + glyph identity, a plain status word. */}
      {subagents.length > 0 && (
        <div data-testid="live-turn-helpers" className="flex flex-wrap items-center gap-x-4 gap-y-2">
          {subagents.map((sub) => {
            const id = helperIdentity(sub.id);
            return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub)} />;
          })}
        </div>
      )}

      {trailOpen && hasDetails && (
        <div
          data-testid="chronicle-spine-drawer"
          className="ml-[9px] flex flex-col gap-2 border-l border-[var(--eh-border-default)] py-0.5 pl-[18px] text-body text-[var(--eh-text-tertiary)]"
        >
          {live.thinking?.trim() && <p className="line-clamp-4 whitespace-pre-wrap">{live.thinking}</p>}
          {groups.length > 0
            ? groups.map((g) => (
                <div key={g.id} className="flex min-w-0 items-center gap-2">
                  {groupIcon(g.kind)}
                  <span className="truncate">{g.summary}</span>
                  {g.count > 1 && <span className="shrink-0 text-caption tabular-nums">{g.count}</span>}
                </div>
              ))
            : visibleSteps.map((step) => (
                <div key={step.id} className={cn("truncate", step.status !== "done" && "text-[var(--eh-text-secondary)]")}>
                  {step.label}
                </div>
              ))}
        </div>
      )}

      {revealedText.length > 0 && (
        <div data-testid="streaming-bubble" className="w-full text-[var(--eh-text-primary)]">
          <Markdown source={revealedText} onOpenLink={onOpenLink} taskRefs resolveTaskTitle={resolveTaskTitle} className={CHAT_PROSE} />
        </div>
      )}
    </div>
  );
}
