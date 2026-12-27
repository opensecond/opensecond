import { useEffect, useMemo, useRef, useState } from "react";
import type { Live } from "@/api/types.ts";
import { LIVE_STEP_KIND } from "@/api/wire.ts";
import { Markdown, cn, useTheme, Icon } from "@/design-system/index.ts";
import { CHAT_PROSE, helperIdentity, helperStatusWord, phaseWord } from "./agent/agentSurfaces.ts";
import { AgentEmblem } from "./agent/AgentEmblem.tsx";
import { LiveGroupIcon } from "./agent/LiveGroupIcon.tsx";
import type { LiveAgentLabel } from "./agent/liveAgents.ts";
import { HelperChip, PhaseWord } from "./agent/ThreadMarks.tsx";
import { TextPacer } from "./pacer.ts";
import { WorkingGroupRow } from "./WorkingGroupRow.tsx";

export interface LiveTurnViewProps {
  live: Live;
  /** Whose turn it is: its emblem and name lead the typing bubble. */
  agent?: LiveAgentLabel | null;
  onOpenLink: (href: string) => void;
  resolveTaskTitle?: (taskId: number) => string | undefined;
  /** Live token streaming mode (enabled in 1:1 direct chats and raw log views; group channels stay buffered). */
  streamRaw?: boolean;
}

/**
 * Room-chat live turn renderer: delegates to the calm WhatsApp-style client-buffered `WorkingGroupRow` typing bubble
 * by default (multi-agent group channels), and streams live tokens via `TextPacer` when `streamRaw={true}` (1:1 direct chats).
 */
export function LiveTurnView({ live, agent, onOpenLink, resolveTaskTitle, streamRaw = false }: LiveTurnViewProps) {
  if (!streamRaw) {
    return <WorkingGroupRow turns={[{ live, agent: agent ?? { id: "main", name: "Assistant" } }]} />;
  }
  return <RawStreamTurnView live={live} agent={agent} onOpenLink={onOpenLink} resolveTaskTitle={resolveTaskTitle} />;
}

function RawStreamTurnView({ live, agent, onOpenLink, resolveTaskTitle }: Omit<LiveTurnViewProps, "streamRaw">) {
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
      <div className="flex items-center gap-2">
        <PhaseWord
          label={label}
          testId="live-turn-phase"
          className="min-w-0 flex-1"
          lead={
            agent ? (
              <span data-testid="live-turn-agent" className="inline-flex min-w-0 shrink-0 items-center gap-[8px]">
                <AgentEmblem id={agent.id} name={agent.name} size={18} active />
                <span className="max-w-[16rem] truncate text-chat font-medium text-[var(--eh-text-muted)]">{agent.name}</span>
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
            className="inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-caption text-[var(--eh-text-faint)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
          >
            <span className="tabular-nums">{detailCount}</span>
            <Icon name="chevron-down" className={cn("h-3 w-3 transition-transform duration-200", trailOpen && "rotate-180")} />
          </button>
        )}
      </div>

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
          className="ml-[9px] flex flex-col gap-2 border-l border-[var(--eh-border)] py-0.5 pl-[18px] text-body text-[var(--eh-text-faint)]"
        >
          {live.thinking?.trim() && <p className="line-clamp-4 whitespace-pre-wrap">{live.thinking}</p>}
          {groups.length > 0
            ? groups.map((g) => (
                <div key={g.id} className="flex min-w-0 items-center gap-2">
                  <LiveGroupIcon kind={g.kind} />
                  <span className="truncate">{g.summary}</span>
                  {g.count > 1 && <span className="shrink-0 text-caption tabular-nums">{g.count}</span>}
                </div>
              ))
            : visibleSteps.map((step) => (
                <div key={step.id} className={cn("truncate", step.status !== "done" && "text-[var(--eh-text-muted)]")}>
                  {step.label}
                </div>
              ))}
        </div>
      )}

      {revealedText.length > 0 && (
        <div data-testid="streaming-bubble" className="w-full text-[var(--eh-text)]">
          <Markdown source={revealedText} onOpenLink={onOpenLink} taskRefs resolveTaskTitle={resolveTaskTitle} className={CHAT_PROSE} />
        </div>
      )}
    </div>
  );
}
