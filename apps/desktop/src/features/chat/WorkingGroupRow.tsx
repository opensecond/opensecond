import { useState } from "react";
import { Icon, cn } from "@/design-system/index.ts";
import { helperIdentity, helperStatusWord, phaseWord } from "./agent/agentSurfaces.ts";
import { AgentEmblem } from "./agent/AgentEmblem.tsx";
import { LiveGroupIcon } from "./agent/LiveGroupIcon.tsx";
import { HelperChip } from "./agent/ThreadMarks.tsx";
import { liveDetails, stackFaces, workingNames, type WorkingTurn } from "./agent/workingGroup.ts";

/** Three quiet typing dots in a wave (still under reduced motion). */
function TypingDots() {
  return (
    <span aria-hidden="true" data-testid="working-group-dots" className="inline-flex shrink-0 items-center gap-[3px]">
      <span className="eh-typing-dot h-[5px] w-[5px] rounded-full bg-[var(--eh-text-secondary)]" />
      <span className="eh-typing-dot h-[5px] w-[5px] rounded-full bg-[var(--eh-text-secondary)]" />
      <span className="eh-typing-dot h-[5px] w-[5px] rounded-full bg-[var(--eh-text-secondary)]" />
    </span>
  );
}

/** One working Agent in the open drawer: its emblem, `Name · phase`, thinking, activity and helpers. */
function WorkingAgentDetail({ live, agent }: WorkingTurn) {
  const details = liveDetails(live);
  const subagents = live.subagents ?? [];
  return (
    <div data-testid={`working-agent-${agent.id}`} className="flex min-w-0 flex-col gap-1.5">
      <div className="flex min-w-0 items-center gap-2">
        <AgentEmblem id={agent.id} name={agent.name} size={18} />
        <span className="max-w-[16rem] truncate text-body font-medium text-[var(--eh-text-secondary)]">{agent.name}</span>
        <span aria-hidden="true" className="text-body text-[var(--eh-text-faint)]">
          ·
        </span>
        <span data-testid={`working-agent-phase-${agent.id}`} className="eh-phase-shimmer min-w-0 truncate text-body">
          {phaseWord(live)}
        </span>
      </div>
      {(details.hasDetails || subagents.length > 0) && (
        <div className="flex min-w-0 flex-col gap-1.5 pl-[26px] text-body text-[var(--eh-text-tertiary)]">
          {details.thinking && <p className="line-clamp-3 whitespace-pre-wrap">{details.thinking}</p>}
          {details.groups.length > 0
            ? details.groups.map((g) => (
                <div key={g.id} className="flex min-w-0 items-center gap-2">
                  <LiveGroupIcon kind={g.kind} />
                  <span className="truncate">{g.summary}</span>
                  {g.count > 1 && <span className="shrink-0 text-caption tabular-nums">{g.count}</span>}
                </div>
              ))
            : details.steps.map((step) => (
                <div key={step.id} className={cn("truncate", step.status !== "done" && "text-[var(--eh-text-secondary)]")}>
                  {step.label}
                </div>
              ))}
          {subagents.length > 0 && (
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pt-0.5">
              {subagents.map((sub) => {
                const id = helperIdentity(sub.id);
                return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub)} />;
              })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * Every Agent still thinking or working in a Channel, in one compact row: their overlapping circles beside one quiet
 * typing pill (`Research Analyst & Release Ops · 3`). A click opens each Agent's phase, thinking and steps beneath it.
 * One Agent alone gets the same row (`Your assistant · Thinking`), so a second one joining simply adds a circle.
 */
export function WorkingGroupRow({ turns }: { turns: readonly WorkingTurn[] }) {
  const [open, setOpen] = useState(false);
  if (turns.length === 0) return null;
  const agents = turns.map((t) => t.agent);
  const { shown, more } = stackFaces(agents);
  const names = workingNames(agents.map((a) => a.name));
  const only = turns.length === 1 ? turns[0] : undefined;
  const solo = only ? phaseWord(only.live) : null;
  const steps = turns.reduce((n, t) => n + liveDetails(t.live).count, 0);
  const said = solo ? `${names} · ${solo}` : `${names} working`;

  return (
    <div data-testid="working-group" data-count={turns.length} className="flex max-w-full flex-col items-start gap-2 self-start">
      <span role="status" aria-live="polite" className="sr-only">
        {said}
      </span>
      <button
        type="button"
        data-testid="working-group-pill"
        aria-expanded={open}
        aria-label={`${said}. ${open ? "Hide" : "Show"} what ${turns.length === 1 ? "it is" : "they are"} doing`}
        onClick={() => setOpen((v) => !v)}
        className="group inline-flex max-w-full items-center gap-2 rounded-full text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--eh-border-heavy)]"
      >
        <span data-testid="working-group-faces" className="flex shrink-0 -space-x-1 pl-0.5">
          {shown.map((a) => (
            <AgentEmblem key={a.id} id={a.id} name={a.name} size={26} cutout />
          ))}
          {more > 0 && (
            <span
              data-testid="working-group-more"
              className="relative inline-flex h-[26px] w-[26px] shrink-0 items-center justify-center rounded-full bg-[var(--eh-control-fill)] text-micro leading-none font-semibold text-[var(--eh-text-secondary)] tabular-nums ring-2 ring-[var(--eh-surface)]"
            >
              +{more}
            </span>
          )}
        </span>
        <span className="inline-flex h-[30px] min-w-0 items-center gap-2 rounded-[18px] border border-[var(--eh-border-light)] bg-[var(--eh-surface-raised)] pr-2.5 pl-3 transition-colors duration-150 group-hover:bg-[var(--eh-control-fill-hover)]">
          <TypingDots />
          <span data-testid="working-group-label" className="min-w-0 max-w-[24rem] truncate text-body">
            <span className="font-medium text-[var(--eh-text-secondary)]">{names}</span>
            {solo && (
              <>
                <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                  {" · "}
                </span>
                <span className="eh-phase-shimmer">{solo}</span>
              </>
            )}
          </span>
          {steps > 0 && (
            <span data-testid="working-group-steps" className="shrink-0 text-caption text-[var(--eh-text-tertiary)] tabular-nums">
              · {steps}
            </span>
          )}
          <Icon
            name="chevron-down"
            aria-hidden="true"
            className={cn("h-3 w-3 shrink-0 text-[var(--eh-text-tertiary)] transition-transform duration-200", open && "rotate-180")}
          />
        </span>
      </button>
      {open && (
        <div
          data-testid="working-group-drawer"
          className="ml-[13px] flex min-w-0 flex-col gap-3 border-l border-[var(--eh-border-default)] py-0.5 pl-[18px]"
        >
          {turns.map((t) => (
            <WorkingAgentDetail key={t.agent.id} live={t.live} agent={t.agent} />
          ))}
        </div>
      )}
    </div>
  );
}
