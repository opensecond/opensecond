import type { AgentRow, Issue, TaskPage } from "@/api/types.ts";
import type { TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { groupResultRounds, roundCount } from "./resultRounds.ts";
import { mediaKind, splitOutputs } from "./threadState.ts";
import type { W4DetailModel, W4Plan, W4Round } from "./TasksW4Detail.tsx";

/** Who is doing a task, by name and by face: its teammate, or the Lead when none is named. */
export function taskTeammate(
  issue: Pick<Issue, "agent">,
  agents: readonly AgentRow[] | null | undefined,
): { name: string; role: TeammateRole } {
  const id = issue.agent?.trim();
  if (!id) return { name: "OpenSecond", role: "lead" };
  const agent = agents?.find((a) => a.id === id || a.name.toLowerCase() === id.toLowerCase());
  return { name: agent?.name ?? id, role: castRoleFor(agent ?? { id, name: id }) };
}

/** "8:40 AM" today, "yesterday", or "Dec 17". */
export function whenLabel(at: string | null | undefined, now = new Date()): string {
  const t = at ? new Date(at) : null;
  if (!t || Number.isNaN(t.getTime())) return "";
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diff = Math.round((day(now) - day(t)) / 86_400_000);
  if (diff === 0) return t.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  if (diff === 1) return "yesterday";
  return t.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

/** A task's pictures and videos as result rounds, oldest first. */
export function liveRounds(issue: Pick<Issue, "artifacts">, now = new Date()): W4Round[] {
  const { media } = splitOutputs(issue.artifacts);
  return groupResultRounds(media).map((round) => ({
    key: `round-${round.n}`,
    n: round.n,
    name: round.label,
    latest: round.latest,
    at: round.at,
    meta: [roundCount(round), whenLabel(round.at, now)].filter(Boolean).join(" · "),
    screens: round.frames.map((f) => {
      const video = mediaKind(f.art) === "video";
      return {
        key: String(f.art.id),
        caption: `${f.no} ${f.title}`,
        src: video ? (f.art.thumb ?? null) : (f.art.thumb ?? f.art.url),
        name: f.art.name,
        video,
      };
    }),
  }));
}

/** The plan as a checklist: the whole plan once the task's page is loaded, else what the summary says. */
export function livePlan(issue: Pick<Issue, "plan">, page: Pick<TaskPage, "fullPlan"> | null): W4Plan | null {
  const steps = page?.fullPlan?.steps?.filter((s) => !s.parent) ?? [];
  if (steps.length > 0) {
    return {
      done: steps.filter((s) => s.state === "done").length,
      total: steps.length,
      steps: steps.map((s) => ({ key: String(s.id), title: s.title, done: s.state === "done" })),
    };
  }
  const plan = issue.plan;
  if (!plan || plan.total <= 0) return null;
  return {
    done: plan.done,
    total: plan.total,
    steps: plan.current ? [{ key: "current", title: plan.current.title, done: false }] : [],
  };
}

export interface LiveDetailContext {
  spaceName?: string | null;
  channelName?: string | null;
  agents?: readonly AgentRow[] | null;
  page: TaskPage | null;
  now?: Date;
  onOpenTask: () => void;
  onOpenChat: (() => void) | null;
  onKeep: () => void;
}

/**
 * The open task from what the server already sends: where it lives, whether it waits on you, the teammate's last line,
 * its result rounds and its plan. Nothing is made up: a part with no data is left out.
 */
export function liveDetailModel(issue: Issue, ctx: LiveDetailContext): W4DetailModel {
  const now = ctx.now ?? new Date();
  const rounds = liveRounds(issue, now);
  const latest = rounds[rounds.length - 1];
  const who = taskTeammate(issue, ctx.agents);
  const waiting = issue.status === "waiting";
  const where = [ctx.spaceName, ctx.channelName ? `#${ctx.channelName.replace(/^#/, "")}` : null].filter(Boolean).join(" · ");
  const last = issue.last?.trim();
  return {
    id: String(issue.id),
    where: where || issue.project || null,
    status: waiting
      ? { label: "Waiting on you", tone: "sun" }
      : issue.status === "working"
        ? { label: "Working", tone: "ok" }
        : issue.status === "done"
          ? { label: "Done", tone: "neutral" }
          : null,
    published: latest
      ? `Round ${latest.n} published ${whenLabel(latest.at, now)} · ${rounds.length} ${rounds.length === 1 ? "round" : "rounds"}`
      : null,
    title: issue.title,
    message: last ? { who: who.name, role: who.role, at: whenLabel(issue.updated, now), text: last } : null,
    rounds,
    ask:
      waiting && latest
        ? {
            label: `Waiting on you · ${whenLabel(issue.updated, now)}`,
            question: `Keep Round ${latest.n}, or ask for changes?`,
            yes: `Yes, keep Round ${latest.n}`,
            onYes: ctx.onKeep,
            changes: "Ask for changes",
            onChanges: ctx.onOpenTask,
          }
        : waiting
          ? {
              label: `Waiting on you · ${whenLabel(issue.updated, now)}`,
              question: issue.action?.trim() || "It needs your answer to go on.",
              yes: "Open it",
              onYes: ctx.onOpenTask,
            }
          : null,
    plan: livePlan(issue, ctx.page),
    onOpenChat: ctx.onOpenChat,
    onOpenTask: ctx.onOpenTask,
  };
}
