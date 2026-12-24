import type { StoreApi } from "zustand/vanilla";
import { hasFeature, type ApnsEnv, type Issue, type LiveActivityRegistration, type OpenSecondState, type RoomRow } from "@/api";
import { HIDDEN_TITLE, effectiveNotificationMode, normalizeRoomNotificationPrefs } from "@/features/notifications/model";
import { inBackground } from "@/log";
import type { SessionState } from "@/state/session";
import { plainText } from "@/ui/markdownParse";

// Live activities on an iPhone: what a task is doing, in the Dynamic Island and on the Lock Screen.
//
// While the app is in front it starts, updates and ends them itself, from the state it polls. For when it isn't, it gives
// a server that has `live_activities` its push tokens, and the server does the same by push
// (`crates/opensecond-server/src/services/push/live_activity.rs`). Both read a task the same way, so an activity shows
// the same whoever brought it up to date: a rule changed here is changed there.

export type LiveActivityStatus = "working" | "waiting" | "done" | "blocked";

/** What never changes about an activity: `OpenSecondActivityAttributes` in Swift, and the attributes of the server's pushes. */
export interface LiveActivityAttributes {
  roomId: number;
  /** Its thread's room, when the work has a thread. */
  threadId?: string;
  taskId?: number;
  channelTitle: string;
  agentName: string;
  deepLinkUrl: string;
}

/** What an activity shows now: the Swift type's `ContentState`. */
export interface LiveActivityContent {
  title: string;
  /** The step it is on, or what it asks of you. */
  stepTitle?: string;
  status: LiveActivityStatus;
  stepsDone?: number;
  stepsTotal?: number;
  updatedAtEpochSeconds: number;
}

/** The iPhone's side: ActivityKit in the app (liveActivityNative.ts), a stand-in in the tests. */
export interface LiveActivityPlatform {
  /** This iPhone has live activities, and they are on for the app. */
  enabled(): boolean;
  /** Hands over the tokens there are, then each change, and the activities you swipe away. */
  watch(listener: LiveActivityListener): void;
  /** The keys of the activities on the screen, the ones the server started among them. */
  shown(): string[];
  /** Shows `content`, starting the activity when there is none (only while the app is in front); false when refused. */
  show(attributes: LiveActivityAttributes, content: LiveActivityContent): Promise<boolean>;
  /** Ends an activity with its last content (null: as it was), leaving it on the Lock Screen for `keepSeconds`. */
  end(key: string, content: LiveActivityContent | null, keepSeconds: number): Promise<void>;
  endAll(): Promise<void>;
  /** The push service this build's tokens belong to. */
  env(): Promise<ApnsEnv>;
}

export interface LiveActivityListener {
  /** The token the server starts activities on this iPhone with. */
  onStartToken(token: string): void;
  /** The token the server updates the activity `key` with. */
  onToken(key: string, token: string): void;
  onDismissed(key: string): void;
}

/** What is kept on the phone between launches. */
export interface LiveActivityKept {
  /** The activities shown whose work goes on: one no longer on the screen was swiped away, and isn't started again. */
  seen: string[];
  /** The server takes the tokens: known before its state is read, as when its push wakes the app in the background. */
  served: boolean;
}

export interface LiveActivityDeps {
  platform: LiveActivityPlatform;
  /** POST and DELETE /api/push/live-activity. */
  register: (registration: LiveActivityRegistration) => Promise<unknown>;
  remove: (activityKey: string) => Promise<unknown>;
  session: Pick<StoreApi<SessionState>, "getState" | "subscribe">;
  keep: { load(): Promise<LiveActivityKept | null>; save(kept: LiveActivityKept): Promise<void> };
  /** The app is in front: iOS lets it start activities only then. */
  active: () => boolean;
  now?: () => number;
}

/** How long a finished activity stays on the Lock Screen, in seconds (the server's `DONE_STAYS`). */
export const DONE_STAYS = 15 * 60;
/** How many are started at a time (the server's `MAX_STARTED`). */
export const MAX_STARTED = 3;
/** The longest text in an activity (the server's `TEXT_LIMIT`). */
const TEXT_LIMIT = 160;
/** Work that hasn't moved for as long as iOS keeps an activity going isn't live: it starts none. */
const FRESH_MS = 8 * 60 * 60 * 1000;
/** A turn in a room with no task gets an activity once it has run this long: most are over before you leave the app. */
export const LONG_TURN_MS = 20 * 1000;

/** Compact Lock Screen / Dynamic Island copy for a waiting decision or choice. */
export function waitingActivityCopy(agentName: string, hasChoices: boolean): string {
  const who = short(agentName) || "Assistant";
  return hasChoices ? `${who} needs a choice · 1 tap` : `${who} needs your yes · 1 tap`;
}

const MAIN_ROOM = 1;
/** The start token's place among the tokens, which are otherwise by activity. */
const START = "";
const RANK: Record<LiveActivityStatus, number> = { waiting: 0, blocked: 1, working: 2, done: 3 };

/** A piece of work as its activity shows it. */
export interface LiveWork {
  key: string;
  attributes: LiveActivityAttributes;
  content: LiveActivityContent;
  /** null: it goes on. Else it is over, and its activity stays this many seconds. */
  over: number | null;
  /** It may get an activity: it goes on, moved lately, and its room isn't muted. */
  starts: boolean;
}

export const taskActivity = (task: number) => `task-${task}`;
export const roomActivity = (room: number) => `room-${room}`;

/** One line of plain text, cut where the server cuts it. */
function short(text: string): string {
  const line = plainText(text).split(/\s+/).filter(Boolean).join(" ");
  const letters = [...line];
  return letters.length <= TEXT_LIMIT
    ? line
    : `${letters
        .slice(0, TEXT_LIMIT - 1)
        .join("")
        .trimEnd()}…`;
}

/** Where a task's work is; null when nothing goes on (not started, parked, put away). An agent's task never waits on you. */
function statusOf(issue: Issue): LiveActivityStatus | null {
  if (issue.kind) return null;
  const live = issue.live;
  if (issue.status === "done") return "done";
  if (issue.status === "waiting" && !issue.agent) return "waiting";
  const going = issue.status === "working" || issue.status === "waiting" || (issue.status === "todo" && live?.state === "running");
  if (!going || (live && ["parked", "held", "scheduled"].includes(live.state))) return null;
  return live?.blocked || issue.plan?.blocker ? "blocked" : "working";
}

/** The line under the title: what you are asked, what blocks the work, or the step it is on. */
function stepOf(issue: Issue, status: LiveActivityStatus): string | null {
  const current = issue.plan?.current?.title;
  const waitingFallback = (issue.decision?.options?.length ?? 0) > 0 ? waitingActivityCopy(issue.agent ?? "Assistant", true) : null;
  const line = {
    waiting: issue.action ?? issue.decision?.question ?? waitingFallback,
    blocked: issue.plan?.blocker ?? issue.live?.waitingOn ?? current,
    working: current ?? issue.live?.doing,
    done: null,
  }[status];
  return line ? short(line) || null : null;
}

/** What the rooms' notification preferences let out: whether an activity may start, and the least of their previews. */
function allowedBy(rooms: (RoomRow | undefined)[], important: boolean, now: number) {
  const prefs = rooms.map((room) => room?.notifications);
  const previews = prefs.map((each) => normalizeRoomNotificationPrefs(each).preview);
  return {
    allowed: prefs.every((each) => {
      const mode = effectiveNotificationMode(each, now);
      return mode === "all" || (mode === "important" && important);
    }),
    preview: previews.includes("hidden") ? "hidden" : previews.includes("room_only") ? "room_only" : "full",
  } as const;
}

/** The work's name and line with what `preview` hides taken out. */
function shown(work: LiveWork, preview: "full" | "room_only" | "hidden"): LiveWork {
  if (preview === "full") return work;
  const { stepTitle: _, ...content } = work.content;
  const attributes = preview === "hidden" ? { ...work.attributes, channelTitle: HIDDEN_TITLE, agentName: HIDDEN_TITLE } : work.attributes;
  return { ...work, attributes, content: { ...content, title: attributes.channelTitle } };
}

const assistantName = (state: OpenSecondState) => (state.emberName?.custom ? short(state.emberName.name) : HIDDEN_TITLE);

function taskWork(state: OpenSecondState, issue: Issue, now: number): LiveWork {
  const status = statusOf(issue);
  const roomId = issue.channelId ?? MAIN_ROOM;
  const threadId = issue.threadRoom ?? null;
  const room = state.rooms?.find((each) => each.id === roomId);
  const thread = threadId === null ? undefined : state.rooms?.find((each) => each.id === threadId);
  const { allowed, preview } = allowedBy([room, thread], status === "waiting" || status === "blocked", now);
  const plan = issue.plan && issue.plan.total > 0 ? issue.plan : null;
  const step = status && stepOf(issue, status);
  const fresh = !(now - Date.parse(issue.updated) > FRESH_MS);
  const work: LiveWork = {
    key: taskActivity(issue.id),
    attributes: {
      roomId,
      ...(threadId === null ? {} : { threadId: String(threadId) }),
      taskId: issue.id,
      channelTitle: room ? short(room.name) : HIDDEN_TITLE,
      agentName: issue.agent ? short(issue.agent) : assistantName(state),
      deepLinkUrl: threadId === null ? `opensecond://task/${issue.id}` : `opensecond://chat?room=${threadId}`,
    },
    content: {
      title: short(issue.title),
      ...(step ? { stepTitle: step } : {}),
      status: status ?? "done",
      ...(plan ? { stepsDone: plan.done, stepsTotal: plan.total } : {}),
      updatedAtEpochSeconds: Math.floor(now / 1000),
    },
    over: status === "done" ? DONE_STAYS : status === null ? 0 : null,
    starts:
      status !== null &&
      status !== "done" &&
      allowed &&
      (issue.live?.state === "running" || (fresh && (plan !== null || status !== "working"))),
  };
  return shown(work, preview);
}

/** The turn going on in `room` (the state's own room says since when), or that it is over. */
function roomWork(state: OpenSecondState, room: RoomRow, now: number): LiveWork {
  const live = state.room === room.id ? state.live : null;
  const going = Boolean(live) || room.busy;
  const { allowed, preview } = allowedBy([room], false, now);
  // A task's own room shows as the task.
  const ofTask = room.task != null || (state.issues ?? []).some((issue) => issue.threadRoom === room.id);
  const since = live?.startedAt ? Date.parse(live.startedAt) : NaN;
  const work: LiveWork = {
    key: roomActivity(room.id),
    attributes: {
      roomId: room.id,
      channelTitle: short(room.name),
      agentName: live?.agentName ? short(live.agentName) : assistantName(state),
      deepLinkUrl: `opensecond://chat?room=${room.id}`,
    },
    content: {
      title: short(room.name),
      status: going ? "working" : "done",
      updatedAtEpochSeconds: Math.floor(now / 1000),
    },
    over: going ? null : DONE_STAYS,
    starts: Boolean(live) && !ofTask && allowed && now - since >= LONG_TURN_MS,
  };
  const doing = going && (live?.doing ?? room.doing);
  if (doing && short(doing)) work.content.stepTitle = short(doing);
  return shown(work, preview);
}

/** The work behind the activity `key`; undefined when this state doesn't say. */
export function workFor(state: OpenSecondState, key: string, now: number): LiveWork | "gone" | undefined {
  const [kind, id] = key.split("-");
  if (kind === "task") {
    const issue = state.issues?.find((each) => each.id === Number(id));
    return issue ? taskWork(state, issue, now) : state.issues ? "gone" : undefined;
  }
  const room = state.rooms?.find((each) => each.id === Number(id));
  return room ? roomWork(state, room, now) : state.rooms ? "gone" : undefined;
}

/** The work that may get an activity: what waits on you first, then what is blocked, then the rest, newest first. */
export function startable(state: OpenSecondState, now: number): LiveWork[] {
  const moved = (issue: Issue) => Date.parse(issue.updated) || 0;
  const tasks = [...(state.issues ?? [])].sort((a, b) => moved(b) - moved(a)).map((issue) => taskWork(state, issue, now));
  const room = state.rooms?.find((each) => each.id === state.room);
  return [...tasks, ...(room ? [roomWork(state, room, now)] : [])]
    .filter((work) => work.starts)
    .sort((a, b) => RANK[a.content.status] - RANK[b.content.status]);
}

/** Everything the activity shows, to skip an update that changes nothing. */
const showing = ({ updatedAtEpochSeconds: _, ...content }: LiveActivityContent) => JSON.stringify(content);

/**
 * Keeps this iPhone's live activities in line with the work, and its push tokens with the server. `sync` takes each
 * state the app reads from the server in use.
 */
export function createLiveActivitySync({ platform, register, remove, session, keep, active, now = Date.now }: LiveActivityDeps) {
  const seen = new Set<string>();
  let served = false;
  /** What each activity was last made to show. */
  const last = new Map<string, string>();
  const tokens = new Map<string, string>();
  /** The tokens the server has. */
  const given = new Map<string, string>();
  let next: OpenSecondState | null = null;
  let syncing: Promise<void> | null = null;
  let giving: Promise<void> | null = null;
  let kept = "";
  let ready: Promise<void> | null = null;
  // Raised when the server in use changes: what was read from the one before says nothing any more.
  let era = 0;

  const signedIn = () => session.getState().status === "signedIn";

  async function save(): Promise<void> {
    const what: LiveActivityKept = { seen: [...seen].sort(), served };
    const text = JSON.stringify(what);
    if (text === kept) return;
    kept = text;
    await keep.save(what);
  }

  function forget(key: string): void {
    seen.delete(key);
    last.delete(key);
    tokens.delete(key);
    given.delete(key);
  }

  async function show(work: LiveWork): Promise<boolean> {
    const what = showing(work.content);
    if (last.get(work.key) === what) return true;
    if (!(await platform.show(work.attributes, work.content))) return false;
    last.set(work.key, what);
    return true;
  }

  /** Brings the activities on the screen in line with `state`, then starts the ones that are missing. */
  async function bring(state: OpenSecondState): Promise<void> {
    const at = now();
    const started = era;
    const onScreen = new Set(platform.shown());
    for (const key of onScreen) seen.add(key);
    for (const key of [...seen]) {
      const work = workFor(state, key, at);
      if (work === undefined) continue;
      if (work === "gone" || work.over !== null) {
        if (onScreen.has(key)) await platform.end(key, work === "gone" ? null : work.content, work === "gone" ? 0 : (work.over ?? 0));
        forget(key);
        onScreen.delete(key);
      } else if (onScreen.has(key)) {
        await show(work);
      }
      if (era !== started) return;
    }
    for (const work of startable(state, at)) {
      if (onScreen.size >= MAX_STARTED || !active() || !platform.enabled()) return;
      if (seen.has(work.key)) continue;
      // Refused (too many on this iPhone, or it left the front meanwhile): the next state tries again.
      if (!(await show(work))) return;
      if (era !== started) return;
      seen.add(work.key);
      onScreen.add(work.key);
    }
  }

  async function run(): Promise<void> {
    await start();
    while (next !== null) {
      const state = next;
      next = null;
      if (!signedIn()) continue;
      served = hasFeature(state, "live_activities");
      await bring(state);
      await save();
      await give();
    }
  }

  /** Gives the server the tokens it doesn't have, one after another. One it didn't take goes with the next state. */
  async function giveAll(): Promise<void> {
    const env = await platform.env();
    for (const [key, token] of [...tokens]) {
      if (!served || !signedIn()) return;
      if (given.get(key) === token || tokens.get(key) !== token) continue;
      const started = era;
      await register({ token, env, ...(key === START ? {} : { activityKey: key }) });
      if (era === started && tokens.get(key) === token) given.set(key, token);
    }
  }

  const waiting = () => served && signedIn() && [...tokens].some(([key, token]) => given.get(key) !== token);

  async function give(): Promise<void> {
    if (giving) {
      await giving.catch(() => undefined);
      if (giving === null && waiting()) await give();
      return;
    }
    if (!waiting()) return;
    giving = giveAll().finally(() => {
      giving = null;
    });
    await giving;
  }

  const listener: LiveActivityListener = {
    onStartToken(token) {
      tokens.set(START, token);
      inBackground(give(), "liveActivity: give start token");
    },
    onToken(key, token) {
      tokens.set(key, token);
      inBackground(give(), "liveActivity: give token");
    },
    onDismissed(key) {
      const known = given.has(key);
      last.delete(key);
      tokens.delete(key);
      given.delete(key);
      seen.add(key);
      inBackground(save(), "liveActivity: save");
      if (known && signedIn()) inBackground(remove(key), "liveActivity: remove");
    },
  };

  /** Reads what was kept, then listens for the tokens; the first call does it, at launch. */
  function start(): Promise<void> {
    ready ??= (async () => {
      const before = await keep.load().catch(() => null);
      for (const key of before?.seen ?? []) seen.add(key);
      served ||= before?.served ?? false;
      platform.watch(listener);
    })();
    return ready;
  }

  /** The activities were of the server before, or of a session that left: they go, and the tokens are given again. */
  function reset(): void {
    era += 1;
    next = null;
    served = false;
    for (const key of [...tokens.keys()]) if (key !== START) tokens.delete(key);
    seen.clear();
    last.clear();
    given.clear();
    // After what a sync has under way, or the activity it is starting would stay.
    const settled = syncing ? syncing.catch(() => undefined) : Promise.resolve();
    inBackground(
      settled.then(() => platform.endAll()),
      "liveActivity: endAll",
    );
    inBackground(save(), "liveActivity: save");
  }

  session.subscribe((now, before) => {
    const left = before.status === "signedIn" && now.status === "signedOut";
    const moved =
      before.status === "signedIn" &&
      now.status === "signedIn" &&
      (now.serverUrl !== before.serverUrl || (before.device !== null && now.device !== before.device));
    if (left || moved) reset();
    else if (now.status === "signedIn" && before.status !== "signedIn") inBackground(give(), "liveActivity: give");
  });

  return {
    start,
    reset,
    /** Takes the newest state; the ones that come while it works are skipped but the last. */
    sync(state: OpenSecondState): Promise<void> {
      next = state;
      syncing ??= run().finally(() => {
        syncing = null;
      });
      return syncing;
    },
  };
}
