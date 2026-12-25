// Wire words re-exported from @opensecond/client-api/wire, plus Metro-inlined EXPO_PUBLIC task-key prefix.
// Zero imports beyond the dependency-free wire module so app.config.ts reads this directly.
import { formatTaskKey, taskKeyPattern, taskKeyPrefixFrom } from "@opensecond/client-api/wire";

export {
  ASSISTANT,
  CONTRACT_TASK_KEY_PREFIX,
  EXTERNAL_THREADS_GROUP,
  EXTERNAL_THREAD_ACTIVITY_PATH,
  LINK_SCHEME,
  LITE_TOKEN_HEADER,
  LIVE_STEP_KIND,
  LIVE_STEP_STATUS,
  LOOKING_HEADER,
  OWNER,
  PLAN_HISTORY_OPENINGS,
  PUSH_CHANNEL,
  SESSION_TASK_ROUTE,
  STEP_STATE,
  TASK_PATH,
  taskKeyPrefixFrom,
  type Author,
  type StepState,
} from "@opensecond/client-api/wire";

/**
 * How the app writes task keys: task 12's key is this followed by 12. Holds no regex metacharacters. Read as
 * `process.env.EXPO_PUBLIC_…` literally, which Metro inlines when it bundles.
 */
export const TASK_KEY_PREFIX = taskKeyPrefixFrom(process.env.EXPO_PUBLIC_OPENSECOND_TASK_KEY_PREFIX);

/** A task's key as the app writes it, from its number. */
export const taskKey = (id: number | string): string => formatTaskKey(id, TASK_KEY_PREFIX);

/** A task key as a regex source, its number captured: for the patterns that find one in a line. */
export const TASK_KEY_PATTERN = taskKeyPattern(TASK_KEY_PREFIX);
