import { useEffect, useMemo, useState } from "react";
import type { Note } from "@/api/types.ts";
import { Badge, CastTile, EmptyState, cn, Icon, TEAMMATE_CAST } from "@/design-system/index.ts";
import { WarmButton, WarmCheck, WarmLabel, WarmPage, WarmProgress, WarmSeg, WarmTag } from "@/design-system/warm/Warm.tsx";
import { localIsoDayNow, mergeBookNotes } from "@opensecond/ext-diary/model";
import { createDiaryBookStorage } from "@opensecond/ext-diary/store";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { ProgressRing } from "@/features/goals/ProgressRing.tsx";
import { W3_DEMO_REVIEW } from "@/features/goals/w3Demo.ts";
import { WorkHeader } from "@/features/goals/WorkHeader.tsx";
import { formatShortDay } from "@/features/projects/DeadlinePopover.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { WeeklyTrendChart } from "./WeeklyTrendChart.tsx";

type ReviewTab = "today" | "week";

const REVIEW_STORAGE = createDiaryBookStorage(desktopRawHostStorage);
const loadDiaryBook = (isPreview: boolean) => REVIEW_STORAGE.load(isPreview);

const GOAL_ROLES = ["coder", "everyday", "guard", "scout", "lead"] as const;

function timeOf(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

function todayLine(): string {
  return new Date().toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
}

function isMacLike(): boolean {
  return typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);
}

/**
 * Work › Review (W3.3): Today (the Lead's day in a few lines, your notes, this week's numbers, your goals and what got
 * done) and This week (the 8-week trend, goal movement, what finished and next week's plan).
 */
export function WeeklyReportPage() {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const demo = useWarmDemo();
  const [tab, setTab] = useState<ReviewTab>("today");
  const [notes, setNotes] = useState<Note[]>(() => mergeBookNotes(loadDiaryBook(connectionMode === "preview")));

  useEffect(() => {
    const isPreview = connectionMode === "preview";
    setNotes(mergeBookNotes(loadDiaryBook(isPreview)));
    const client = store.getState().getClient();
    if (!client || isPreview) return undefined;
    const ctrl = new AbortController();
    client
      .listNotes(ctrl.signal)
      .then((page) => {
        if (ctrl.signal.aborted) return;
        setNotes((local) => {
          const byUid = new Map(page.notes.map((n) => [n.uid, n] as const));
          for (const n of local) if (!byUid.has(n.uid)) byUid.set(n.uid, n);
          return [...byUid.values()];
        });
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, store]);

  const today = localIsoDayNow();
  const todayNotes = useMemo(
    () => notes.filter((n) => n.day === today && n.who !== "assistant" && n.text.trim()).sort((a, b) => b.at.localeCompare(a.at)),
    [notes, today],
  );

  const openNote = () => store.getState().setQuickNoteOpen(true);
  const noteKey = isMacLike() ? "⇧⌘N" : "Ctrl⇧N";
  const header = (
    <WorkHeader
      active="review"
      action={
        <WarmButton
          size="sm"
          data-testid="review-search-notes"
          icon={<Icon name="search" aria-hidden="true" className="h-4 w-4" />}
          onClick={() => store.getState().navigate({ kind: "diary" })}
        >
          Search notes
        </WarmButton>
      }
    />
  );

  const top = (
    <div className="flex items-center justify-between gap-6">
      <div>
        <div className="wk-xs wk-ft font-medium">{demo ? W3_DEMO_REVIEW.date : todayLine()}</div>
        <h1 className="wk-h1 mt-0.5">Review</h1>
        <p className="wk-sub">Your day and your week. Your notes and what your teammates did, in one place.</p>
      </div>
      <WarmSeg<ReviewTab>
        label="Review"
        testId="review-tab"
        value={tab}
        onChange={setTab}
        options={[
          { id: "today", label: "Today" },
          { id: "week", label: "This week" },
        ]}
      />
    </div>
  );

  const notesBlock = (
    <section aria-label="Your notes" className="mt-[22px]">
      <div className="flex items-baseline gap-2">
        <b className="wk-sm">Your notes</b>
        <span className="wk-xs wk-ft">
          {demo ? W3_DEMO_REVIEW.notes.length : todayNotes.length} today · OpenSecond reads them, it won’t reply
        </span>
      </div>
      <button type="button" data-testid="review-note-input" className="w3-note-in" onClick={openNote}>
        <Icon name="plus" aria-hidden="true" className="h-4 w-4 shrink-0" />
        <span className="flex-1">What’s on your mind?</span>
        <span className="wk-ks">{noteKey}</span>
      </button>
      <div className="mt-1">
        {demo
          ? W3_DEMO_REVIEW.notes.map((n) => (
              <div key={n.at} className="w3-note">
                <time>{n.at}</time>
                <p>{n.text}</p>
                <span>{n.tag}</span>
              </div>
            ))
          : todayNotes.map((n) => (
              <div key={n.uid} className="w3-note" data-testid="review-note">
                <time dateTime={n.at}>{timeOf(n.at)}</time>
                <p>{n.text}</p>
              </div>
            ))}
      </div>
    </section>
  );

  if (demo) {
    return (
      <WarmPage testId="weekly-report-page" look="w3.3">
        {header}
        <div className="wk-scroll">
          <div className="wk-pg">
            {top}
            {tab === "today" ? (
              <div className="w3-review">
                <div>
                  <div className="wk-cw w3-brief">
                    <div className="flex items-center gap-3">
                      <CastTile role="lead" size={36} radius={11} />
                      <div>
                        <b className="text-[length:var(--wk-text-dense)]">Today, from OpenSecond</b>
                        <div className="wk-xs wk-ft">{W3_DEMO_REVIEW.written}</div>
                      </div>
                    </div>
                    <p>{W3_DEMO_REVIEW.brief.map((part, i) => (typeof part === "string" ? part : <b key={i}>{part.b}</b>))}</p>
                  </div>
                  {notesBlock}
                </div>
                <div className="grid content-start gap-4">
                  <div className="wk-card px-[18px] py-4">
                    <div className="flex items-center justify-between">
                      <b className="wk-sm">This week</b>
                      <span className="wk-xs wk-ft">{W3_DEMO_REVIEW.range}</span>
                    </div>
                    <div className="w3-stats">
                      {W3_DEMO_REVIEW.stats.map((st) => (
                        <div key={st.label} className="w3-stat">
                          <span>{st.label}</span>
                          <b>{st.value}</b>
                          <small>{st.note}</small>
                        </div>
                      ))}
                    </div>
                    <button
                      type="button"
                      data-testid="weekly-report-goals"
                      className="mt-4 block"
                      onClick={() => store.getState().navigate({ kind: "goals" })}
                    >
                      <WarmLabel as="p">Against your goals</WarmLabel>
                    </button>
                    <div className="mt-1">
                      {W3_DEMO_REVIEW.goals.map((g) => (
                        <div key={g.rank} className="w3-agoal">
                          <WarmTag className="w-[26px] justify-center px-0">{g.rank}</WarmTag>
                          <span className="truncate">{g.title}</span>
                          <WarmProgress value={g.pct} label={g.title} color={g.role ? TEAMMATE_CAST[g.role].deep : undefined} />
                          <span>
                            {"drifting" in g && g.drifting && <span aria-hidden="true" className="wk-dot sun" />}
                            {g.right}
                          </span>
                        </div>
                      ))}
                    </div>
                    <div className="w3-nudge">
                      <span className="flex-1">{W3_DEMO_REVIEW.nudge.text}</span>
                      <WarmButton size="sm" tone="sun">
                        {W3_DEMO_REVIEW.nudge.yes}
                      </WarmButton>
                    </div>
                  </div>
                  <div className="wk-card px-[18px] py-3.5">
                    <div className="flex items-center justify-between">
                      <b className="wk-sm">Done today</b>
                      <span className="wk-xs wk-ft">{W3_DEMO_REVIEW.done.length}</span>
                    </div>
                    <div className="mt-1.5">
                      {W3_DEMO_REVIEW.done.map((d) => (
                        <div key={d.title} className="w3-done">
                          <WarmCheck checked square label={d.title} />
                          <span>{d.title}</span>
                          <span>{d.who}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                </div>
              </div>
            ) : (
              <p className="wk-sub mt-6">The week view fills in from your real workspace.</p>
            )}
          </div>
        </div>
      </WarmPage>
    );
  }

  if (!state) {
    return (
      <WarmPage testId="weekly-report-loading" look="w3.3">
        {header}
        <div className="wk-pg wk-mt">Loading…</div>
      </WarmPage>
    );
  }

  const report = state.report ?? null;
  const reportGoals = report?.goals ?? [];
  const reportDone = report?.done ?? [];
  const weeks = report?.weeks ?? [];
  const thisWeekCount = weeks[weeks.length - 1] ?? 0;
  const lastWeekCount = weeks[weeks.length - 2] ?? null;
  const byTeammates = reportDone.filter((d) => d.owner === "assistant").length;
  const quietGoal = reportGoals.find((g) => g.done === 0) ?? null;
  const maxGoalDone = Math.max(1, ...reportGoals.map((g) => g.done));
  const goalsHidden = Boolean(state.ui?.hideGoals);

  const thisWeekCard = report && (
    <div className="wk-card px-[18px] py-4" data-testid="review-this-week">
      <div className="flex items-center justify-between">
        <b className="wk-sm">This week</b>
        {report.weekStarts?.length ? (
          <span className="wk-xs wk-ft">Since {formatShortDay(report.weekStarts[report.weekStarts.length - 1])}</span>
        ) : null}
      </div>
      <div className="w3-stats">
        <div className="w3-stat">
          <span>Tasks finished</span>
          <b>{thisWeekCount}</b>
          {lastWeekCount != null && (
            <small>
              {thisWeekCount - lastWeekCount >= 0 ? "+" : "−"}
              {Math.abs(thisWeekCount - lastWeekCount)} on last week
            </small>
          )}
        </div>
        <div className="w3-stat">
          <span>By your teammates</span>
          <b>{byTeammates}</b>
          <small>of {reportDone.length} finished</small>
        </div>
      </div>
      {!goalsHidden && reportGoals.length > 0 && (
        <>
          <button
            type="button"
            data-testid="weekly-report-goals"
            className="mt-4 block"
            onClick={() => store.getState().navigate({ kind: "goals" })}
          >
            <WarmLabel as="p">Against your goals</WarmLabel>
          </button>
          <div className="mt-1">
            {reportGoals.map((g, i) => {
              const role = GOAL_ROLES[i % GOAL_ROLES.length]!;
              return (
                <button
                  key={g.id}
                  type="button"
                  className="w3-agoal"
                  onClick={() => store.getState().navigate({ kind: "goal", goalId: g.id })}
                >
                  <WarmTag className="w-[26px] justify-center px-0">{i + 1}</WarmTag>
                  <span className="truncate">{g.short ?? g.title}</span>
                  <WarmProgress value={g.done / maxGoalDone} label={g.title} color={g.done > 0 ? TEAMMATE_CAST[role].deep : undefined} />
                  <span>
                    {g.done === 0 && <span aria-hidden="true" className="wk-dot sun" />}
                    {g.done > 0 ? `${g.done} done` : "drifting"}
                  </span>
                </button>
              );
            })}
          </div>
          {quietGoal && (
            <div className="w3-nudge" data-testid="review-goal-nudge">
              <span className="flex-1">{`“${quietGoal.short ?? quietGoal.title}” got nothing this week. Make time for it?`}</span>
              <WarmButton
                size="sm"
                tone="sun"
                onClick={() => {
                  store.getState().setDraft(1, `Help me make time for “${quietGoal.title}” this week: `);
                  store.getState().selectRoom(1);
                }}
              >
                Yes, plan it
              </WarmButton>
            </div>
          )}
        </>
      )}
    </div>
  );

  const doneCard = report && (
    <div className="wk-card px-[18px] py-3.5">
      <div className="flex items-center justify-between">
        <b className="wk-sm">Done this week</b>
        <span className="wk-xs wk-ft">{reportDone.length}</span>
      </div>
      <div className="mt-1.5">
        {reportDone.length === 0 ? (
          <p className="wk-sm wk-mt py-1.5">Nothing finished yet this week.</p>
        ) : (
          reportDone.map((item) => (
            <button
              key={item.id}
              type="button"
              className="w3-done"
              onClick={() => openThreadInPane(store, { kind: "task", taskId: item.id })}
            >
              <WarmCheck checked square label={item.title} />
              <span>{item.title}</span>
              <span>{item.owner !== "assistant" ? "You" : "Teammates"}</span>
            </button>
          ))
        )}
      </div>
    </div>
  );

  return (
    <WarmPage testId="weekly-report-page" look="w3.3">
      {header}
      <div className="wk-scroll">
        <div className="wk-pg">
          {top}
          {!report ? (
            <div className="mt-8">
              <EmptyState
                icon={<Icon name="compass" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No weekly report yet"
                description="Finish a few tasks and your week shows up here."
                action={
                  goalsHidden ? undefined : (
                    <WarmButton size="sm" data-testid="weekly-report-goals" onClick={() => store.getState().navigate({ kind: "goals" })}>
                      Goals
                    </WarmButton>
                  )
                }
              />
              {notesBlock}
            </div>
          ) : tab === "today" ? (
            <div className="w3-review">
              <div>{notesBlock}</div>
              <div className="grid content-start gap-4">
                {thisWeekCard}
                {doneCard}
              </div>
            </div>
          ) : (
            <WeekDetail report={report} />
          )}
        </div>
      </div>
    </WarmPage>
  );
}

function WeekDetail({ report }: { report: NonNullable<NonNullable<ReturnType<typeof useWeekState>>["report"]> }) {
  const store = useWorkspaceStoreApi();
  const state = useWeekState();
  const goals = useMemo(() => state?.goals ?? [], [state?.goals]);
  const todos = useMemo(() => state?.todos ?? [], [state?.todos]);
  const projects = useMemo(() => state?.projects ?? [], [state?.projects]);
  const reportWeeks = report.weeks ?? [];
  const reportGoals = report.goals ?? [];
  const thisWeekCount = reportWeeks[reportWeeks.length - 1] ?? 0;
  const nextWeekProjects = useMemo(
    () =>
      projects
        .filter((p) => p.status === "active")
        .sort((a, b) => {
          if (a.deadline && b.deadline) return a.deadline.localeCompare(b.deadline);
          if (a.deadline) return -1;
          if (b.deadline) return 1;
          return (a.priority || 99) - (b.priority || 99);
        }),
    [projects],
  );
  const hideGoals = Boolean(state?.ui?.hideGoals);
  const hideProjects = Boolean(state?.ui?.hideProjects);

  return (
    <div className="mt-[22px] flex flex-col gap-4" data-testid="review-week">
      {report.concern && (
        <div className="wk-cw px-5 py-4">
          <WarmLabel as="p">Above all</WarmLabel>
          <div className="mt-1 text-section-title font-semibold">{report.concern.title}</div>
          <div className="wk-sm wk-mt">{report.concern.why}</div>
        </div>
      )}
      {reportWeeks.length > 0 && (
        <div className="wk-card px-5 py-4">
          <div className="mb-2 flex items-center justify-between">
            <b className="wk-sm">The last {reportWeeks.length} weeks</b>
            <span className="wk-xs wk-ft">
              {thisWeekCount} this week{report.since ? ` · since ${formatShortDay(report.since)}` : ""}
            </span>
          </div>
          <WeeklyTrendChart weeks={reportWeeks} weekStarts={report.weekStarts} since={report.since} />
        </div>
      )}
      {!hideGoals && goals.length > 0 && (
        <div className="wk-card px-5 py-4">
          <b className="wk-sm">Goal movement</b>
          <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-3">
            {goals.map((g) => {
              const gTodos = todos.filter((t) => t.goal === g.id);
              const done = gTodos.filter((t) => Boolean(t.done)).length;
              const total = gTodos.length;
              const color = `var(--eh-goal-${((Math.max(1, g.rank) - 1) % 7) + 1})`;
              return (
                <button
                  key={g.id}
                  type="button"
                  onClick={() => store.getState().navigate({ kind: "goal", goalId: g.id })}
                  className="flex items-center gap-3 rounded-[12px] bg-[var(--eh-surface-raised)] p-3 text-left hover:bg-[var(--eh-hover)]"
                >
                  <ProgressRing value={done} max={total || 1} size={46} strokeWidth={5.5} color={color} />
                  <span className="min-w-0">
                    <span className="block truncate text-list font-semibold">{g.short ?? g.title}</span>
                    <span className="wk-xs wk-mt tabular-nums">{total > 0 ? `${done} of ${total}` : "Nothing yet"}</span>
                  </span>
                </button>
              );
            })}
          </div>
          {!hideProjects && reportGoals.length > 0 && (
            <div className="mt-3 flex flex-col gap-1">
              {reportGoals.flatMap((rg) =>
                (rg.projects ?? []).map((rp) => (
                  <button
                    key={`${rg.id}-${rp.id}`}
                    type="button"
                    onClick={() => store.getState().navigate({ kind: "project", projectId: rp.id })}
                    className="flex items-center justify-between gap-2 rounded-[8px] px-2 py-1.5 text-left hover:bg-[var(--eh-hover)]"
                  >
                    <span className="flex items-center gap-2 text-list">
                      <span
                        aria-hidden="true"
                        className={cn(
                          "h-2 w-2 rounded-full",
                          rp.health === "late"
                            ? "bg-[var(--eh-danger)]"
                            : rp.health === "at_risk"
                              ? "bg-[var(--eh-sun)]"
                              : "bg-[var(--eh-success)]",
                        )}
                      />
                      {rp.name}
                      <span className="wk-ft">· {rg.short ?? rg.title}</span>
                    </span>
                    <Badge tone={rp.doneWeek > 0 ? "success" : "neutral"} variant="soft">
                      {rp.doneWeek} done · {rp.open} open
                    </Badge>
                  </button>
                )),
              )}
            </div>
          )}
        </div>
      )}
      {nextWeekProjects.length > 0 && (
        <div className="wk-card px-5 py-4">
          <b className="wk-sm">Next week, by project and deadline</b>
          <div className="mt-2 flex flex-col gap-0.5">
            {nextWeekProjects.map((proj) => (
              <button
                key={proj.id}
                type="button"
                onClick={() => store.getState().navigate({ kind: "project", projectId: proj.id })}
                className="flex items-center justify-between gap-2 rounded-[8px] px-2 py-2 text-left hover:bg-[var(--eh-hover)]"
              >
                <span className="min-w-0">
                  <span className="block truncate text-list font-medium">{proj.name}</span>
                  <span className="wk-xs wk-mt tabular-nums">
                    {proj.open} open · {proj.hoursLeft}h est
                    {proj.deadline ? ` · Due ${formatShortDay(proj.deadline)}${proj.hard ? " (hard)" : ""}` : ""}
                  </span>
                </span>
                <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function useWeekState() {
  return useWorkspace((s) => s.state);
}
