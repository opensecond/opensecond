// The wire words: values the API contract spells, each written once here and read from here. No
// imports, so app.config.ts reads it too.

/**
 * How the server names the person OpenSecond works for: a task's owner, a history line's or a session step's author, who
 * controls the browser.
 */
export const OWNER = "owner";

/** How the server names the assistant itself in the same places, and as a task reply's recipient. */
export const ASSISTANT = "assistant";

/** The request header that tells the server which room is on screen (GET /api/state). */
export const LOOKING_HEADER = "X-OpenSecond-Looking";

/** The request header a message (POST /api/talk) carries the account's sign-in token for Ember Lite in. */
export const LITE_TOKEN_HEADER = "X-Ember-Lite-Token";

/** The Android notification channel the server's pushes name. */
export const PUSH_CHANNEL = "opensecond";

/** The app's link scheme: the links pushes and messages carry (a task, a room, a session). */
export const LINK_SCHEME = "opensecond://";

/** How the API contract's task keys start: task 12's key is this followed by 12. */
export const CONTRACT_TASK_KEY_PREFIX = "T-";

/**
 * How a task key's prefix may be spelt: letters, then digits or letters, then a dash ("T-", "OT-"). So it holds no regex
 * metacharacters.
 */
const KEY_PREFIX = /^[A-Za-z][A-Za-z0-9]*-$/;

/**
 * The task-key prefix a build shows, from EXPO_PUBLIC_OPENSECOND_TASK_KEY_PREFIX: unset or blank is the contract's. Anything that
 * isn't a prefix throws, which stops the build when app.config.ts reads it.
 */
export function taskKeyPrefixFrom(value: string | undefined): string {
  const given = value?.trim() ?? "";
  if (given === "") return CONTRACT_TASK_KEY_PREFIX;
  if (!KEY_PREFIX.test(given)) throw new Error(`The task-key prefix "${given}" isn't letters and digits ending in a dash, like "T-"`);
  return given;
}

/**
 * How the app writes task keys: task 12's key is this followed by 12. Holds no regex metacharacters. Read as
 * `process.env.EXPO_PUBLIC_…` literally, which Metro inlines when it bundles.
 */
export const TASK_KEY_PREFIX = taskKeyPrefixFrom(process.env.EXPO_PUBLIC_OPENSECOND_TASK_KEY_PREFIX);

/** A task's key as the app writes it, from its number. */
export const taskKey = (id: number | string): string => `${TASK_KEY_PREFIX}${id}`;

/** A task key as a regex source, its number captured: for the patterns that find one in a line. */
export const TASK_KEY_PATTERN = `${TASK_KEY_PREFIX}(\\d+)`;

/** The environments page's group (GET /api/environments) that holds the external threads' apps. */
export const EXTERNAL_THREADS_GROUP = "t3";

/** Where an external thread's latest activity is read (GET, read-only). */
export const EXTERNAL_THREAD_ACTIVITY_PATH = "/api/t3/activity";

/** What kind of step a turn's live step is (`Live.steps[].kind`). An open set: a newer word reads as a tool call. */
export const LIVE_STEP_KIND = { thinking: "thinking", tool: "tool", subagent: "subagent", system: "system" } as const;

/** Where a turn's live step is (`Live.steps[].status`). An open set: a word the app doesn't know reads as running. */
export const LIVE_STEP_STATUS = { running: "running", done: "done", failed: "failed" } as const;

/**
 * Where a step of a task's plan is (a plan step's and the current step's `state`): not started, being worked on, done
 * (ticked), stuck on what its note says, left out. An open set: a state the app doesn't know reads as not started.
 */
export const STEP_STATE = { todo: "todo", doing: "doing", done: "done", blocked: "blocked", skipped: "skipped" } as const;

/** One of the plan step states the app knows. */
export type StepState = (typeof STEP_STATE)[keyof typeof STEP_STATE];

/**
 * How the lines a server that keeps plans writes in a task's history start when they are about its plan: a step ticked,
 * started, skipped, reopened or blocked, a step added, renamed or noted, the whole plan written, its estimate changed, a
 * turn that ended with no plan.
 */
export const PLAN_HISTORY_OPENINGS = [
  "Ticked: ",
  "Started: ",
  "Skipped: ",
  "Reopened: ",
  "Blocked: ",
  "Added step: ",
  "Renamed step: ",
  "Updated step: ",
  "Note on ",
  "Plan set: ",
  "Plan estimate",
  "A turn ended with no plan",
] as const;

/** Who a task, a line or a step is from. */
export type Author = typeof OWNER | typeof ASSISTANT;

/**
 * The last part of the route that moves a session to another task (POST /api/runner/sessions/<id>/<this>, `{ task }`),
 * on a server that keeps task plans: its next turns work on that task.
 */
export const SESSION_TASK_ROUTE = "task";

/**
 * How one task's path starts, its id after it (`/api/tasks/<id>`): PATCH it with `{ title }` (1 to 200 characters) to
 * rename the task, answered with the task as it is now.
 */
export const TASK_PATH = "/api/tasks/";
