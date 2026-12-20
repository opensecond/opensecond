import type { Day, Instant } from "./common.ts";

/** How a goal moves. */
export type GoalHealth = "moving" | "quiet" | "drifting" | (string & {});

/** What a goal link points at. */
export type GoalLinkKind = "space" | "channel" | "task" | (string & {});

/** The owner's guiding north star. */
export interface Concern {
  title: string;
  why: string;
}

/** A link of a goal, with what it points at by name. */
export interface GoalLinkRef {
  targetKind: GoalLinkKind;
  targetId: string;
  name: string;
  key?: string | null;
  spaceId?: number | null;
}

/** One link to add or remove. */
export interface GoalLinkWrite {
  targetKind: GoalLinkKind;
  targetId: string;
}

/** `GET`, `POST`, `PUT`, `DELETE /api/goals/{id}/links`. */
export interface GoalLinks {
  goalId: number;
  links: GoalLinkRef[];
}

/** `PUT /api/goals/{id}/links`. */
export interface GoalLinksPut {
  links: GoalLinkWrite[];
}

/** A goal's steps week by week over the last 8 weeks. */
export interface GoalMomentum {
  doneThisWeek: number;
  doneLastWeek: number;
  weeklyTrend: number[];
  weekStarts: Instant[];
  health: GoalHealth;
}

/** One goal on the Compass (`GET /api/goals/compass`). */
export interface CompassGoal {
  id: number;
  rank: number;
  title: string;
  short?: string | null;
  why: string;
  status?: string | null;
  deadline?: Day | null;
  nudgeSnoozedUntil?: string | null;
  links?: GoalLinkRef[];
  momentum: GoalMomentum;
  openTasksCount: number;
  nextDeadline?: Day | null;
}

/** A drift nudge raised for a stalled top/due-soon goal. */
export interface DriftNudge {
  goalId: number;
  reason: string;
  suggestedAction: string;
  canSnooze: boolean;
}

/** `GET /api/goals/compass`. */
export interface GoalCompass {
  ultimateConcern?: Concern | null;
  goals: CompassGoal[];
  nudges: DriftNudge[];
  weekStart: Instant;
}

/** `PATCH /api/goals/{id}`. */
export interface GoalPatch {
  title?: string | null;
  why?: string | null;
  rank?: number | null;
  short?: string | null;
  deadline?: Day | null;
  nudgeSnoozedUntil?: string | null;
}

/** `POST /api/goals/{id}/nudge/snooze`. */
export interface SnoozeNudge {
  until?: string | null;
}

/** `goals` SSE event payload on `GET /api/live`. */
export interface GoalsEvent {
  goalId?: number | null;
  change: "set" | "dropped" | "links" | "snoozed" | (string & {});
}
