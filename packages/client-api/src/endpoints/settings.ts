// License: PolyForm-Noncommercial-1.0.0

import type {
  BuiltinAiTestResult,
  BuiltinAiUpdate,
  BuiltinAiView,
  EmberName,
  EmberNameReply,
  EnvActionRequest,
  EnvironmentsPage,
  FactsPage,
  ForgetPreview,
  IntakePrivacyConfig,
  IntakePrivacyUpdate,
  LiteTokenReply,
  OnboardingOpenStepResponse,
  OnboardingSeedResponse,
  OnboardingStateResponse,
  OnboardingStepAction,
  OnboardingStepId,
  RoomTargetChange,
  RoomTargetPage,
  SettingsChange,
  SettingsReply,
  SwitchAction,
  SwitchPage,
  ThemeChange,
  ThemePage,
  ThemeReply,
  UsageCheckReply,
  WaitlistEntry,
  Waitlists,
} from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by settings, theme, ember, onboarding, switches, environments, and facts client helpers. */
export type SettingsHttp = Pick<OpenSecondHttp, "get" | "post" | "put">;

/** Optional query parameters for listing remembered facts (`GET /api/facts`). */
export interface FactsQuery {
  spaceId?: number;
}

/** Route for applying owner settings actions (`POST /api/settings`). */
export const SETTINGS_PATH = "/api/settings";

/** Route for reading or changing the shared color theme (`GET` / `POST /api/theme`). */
export const THEME_PATH = "/api/theme";

/** Route for reading or renaming the ember (`GET` / `POST /api/ember/name`). */
export const EMBER_NAME_PATH = "/api/ember/name";

/** Route for reading or updating built-in AI model settings (`GET` / `PUT /api/settings/builtin-ai`). */
export const BUILTIN_AI_PATH = "/api/settings/builtin-ai";

/** Route for testing built-in AI model settings (`POST /api/settings/builtin-ai/test`). */
export const BUILTIN_AI_TEST_PATH = "/api/settings/builtin-ai/test";

/** Route for reading or updating local-only intake privacy settings (`GET` / `PUT /api/privacy/intake`). */
export const INTAKE_PRIVACY_PATH = "/api/privacy/intake";

/** Route for updating the in-memory Ember Lite account token (`PUT /api/account/lite-token`). */
export const LITE_TOKEN_PATH = "/api/account/lite-token";

/** Route for reading or toggling MCP/skill switches (`GET` / `POST /api/switches`). */
export const SWITCHES_PATH = "/api/switches";

/** Route for reading connected environments and live status (`GET /api/environments`). */
export const ENVIRONMENTS_PATH = "/api/environments";

/** Route for executing an environment action (`POST /api/environments/check`). */
export const ENVIRONMENTS_CHECK_PATH = "/api/environments/check";

/** Route for triggering a Claude account usage check (`POST /api/usage/check`). */
export const USAGE_CHECK_PATH = "/api/usage/check";

/** Route for listing waitlists (`GET /api/waitlist`). */
export const WAITLISTS_PATH = "/api/waitlist";

/** Route for reading First Steps onboarding state (`GET /api/onboarding`). */
export const ONBOARDING_PATH = "/api/onboarding";

/** Route for idempotently seeding onboarding in `# Main` (`POST /api/onboarding/seed`). */
export const ONBOARDING_SEED_PATH = "/api/onboarding/seed";

/** Route for dismissing First Steps onboarding (`POST /api/onboarding/dismiss`). */
export const ONBOARDING_DISMISS_PATH = "/api/onboarding/dismiss";

/** Route for reading known facts and trial rules (`GET /api/facts`). */
export const FACTS_PATH = "/api/facts";

/** Route for previewing records referencing a fact before forgetting (`GET /api/facts/forget`). */
export const FACT_FORGET_PATH = "/api/facts/forget";

/** Default timeout for settings, switch, and environment listing requests. */
export const SETTINGS_REQUEST_TIMEOUT_MS = 30_000;

/** Timeout for built-in AI test prompts. */
export const SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS = 45_000;

/** Timeout for environment check actions. */
export const SETTINGS_ENV_CHECK_TIMEOUT_MS = 60_000;

/** Path helper for `GET` / `POST /api/rooms/{id}/target`. */
export function roomTargetPath(room: number): string {
  return `/api/rooms/${encodeURIComponent(String(room))}/target`;
}

/** Path helper for `PUT /api/waitlist/{list}`. */
export function waitlistPath(list: string): string {
  return `${WAITLISTS_PATH}/${encodeURIComponent(list)}`;
}

/** Path helper for `POST /api/onboarding/steps/{step_id}`. */
export function onboardingStepPath(stepId: OnboardingStepId | (string & {})): string {
  return `${ONBOARDING_PATH}/steps/${encodeURIComponent(stepId)}`;
}

/** Path helper for `POST /api/onboarding/steps/{step_id}/open`. */
export function onboardingStepOpenPath(stepId: OnboardingStepId | (string & {})): string {
  return `${onboardingStepPath(stepId)}/open`;
}

/** Creates a typed client facade bound to `http` covering settings, theme, ember, privacy, switches, environments, onboarding, and facts. */
export function createSettingsClient(http: SettingsHttp) {
  return {
    /** POST /api/settings: applies one or more settings actions and returns the updated room state. */
    apply: (change: SettingsChange, signal?: AbortSignal): Promise<SettingsReply> =>
      http.post<SettingsReply>(
        SETTINGS_PATH,
        change,
        signal ? { signal, timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS } : { timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS },
      ),
    /** GET /api/theme: reads current theme choice, tokens, contrast facts, and presets. */
    getTheme: (signal?: AbortSignal): Promise<ThemePage> => http.get<ThemePage>(THEME_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/theme: saves theme changes and returns the updated theme page reply. */
    setTheme: (change: ThemeChange, signal?: AbortSignal): Promise<ThemeReply> =>
      http.post<ThemeReply>(THEME_PATH, change, signal ? { signal } : undefined),
    /** POST /api/theme: previews a custom accent hex without persisting changes. */
    previewTheme: (accent: string, signal?: AbortSignal): Promise<ThemeReply> =>
      http.post<ThemeReply>(THEME_PATH, { accent, preview: true }, signal ? { signal } : undefined),
    /** GET /api/ember/name: reads the configured ember name. */
    getEmberName: (signal?: AbortSignal): Promise<EmberName> =>
      http.get<EmberName>(EMBER_NAME_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/ember/name: updates or resets (`null`) the ember name. */
    renameEmber: (name: string | null): Promise<EmberNameReply> => http.post<EmberNameReply>(EMBER_NAME_PATH, { name }),
    /** GET /api/rooms/{id}/target: reads a room's active target and available huts. */
    getRoomTarget: (room: number, signal?: AbortSignal): Promise<RoomTargetPage> =>
      http.get<RoomTargetPage>(roomTargetPath(room), undefined, signal ? { signal } : undefined),
    /** POST /api/rooms/{id}/target: updates a room's execution target. */
    setRoomTarget: (room: number, change: RoomTargetChange): Promise<RoomTargetPage> =>
      http.post<RoomTargetPage>(roomTargetPath(room), change),
    /** GET /api/settings/builtin-ai: reads how built-in AI services are configured. */
    getBuiltinAi: (signal?: AbortSignal): Promise<BuiltinAiView> =>
      http.get<BuiltinAiView>(BUILTIN_AI_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/settings/builtin-ai: updates built-in AI configuration. */
    setBuiltinAi: (update: BuiltinAiUpdate): Promise<BuiltinAiView> => http.put<BuiltinAiView>(BUILTIN_AI_PATH, update),
    /** POST /api/settings/builtin-ai/test: tests unsaved `update` or saved built-in AI configuration. */
    testBuiltinAi: (update?: BuiltinAiUpdate, signal?: AbortSignal): Promise<BuiltinAiTestResult> =>
      http.post<BuiltinAiTestResult>(
        BUILTIN_AI_TEST_PATH,
        update ?? {},
        signal ? { signal, timeoutMs: SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS } : { timeoutMs: SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS },
      ),
    /** GET /api/privacy/intake: reads local-only intake privacy rules and overrides. */
    getIntakePrivacy: (signal?: AbortSignal): Promise<IntakePrivacyConfig> =>
      http.get<IntakePrivacyConfig>(INTAKE_PRIVACY_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/privacy/intake: replaces supplied local-only intake privacy fields. */
    setIntakePrivacy: (update: IntakePrivacyUpdate): Promise<IntakePrivacyConfig> =>
      http.put<IntakePrivacyConfig>(INTAKE_PRIVACY_PATH, update),
    /** PUT /api/account/lite-token: hands the server an in-memory Ember Lite sign-in token (`null` clears it). */
    putLiteToken: (token: string | null): Promise<LiteTokenReply> => http.put<LiteTokenReply>(LITE_TOKEN_PATH, { token }),
    /** GET /api/switches: lists MCP server and skill switches. */
    getSwitches: (signal?: AbortSignal): Promise<SwitchPage> =>
      http.get<SwitchPage>(SWITCHES_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/switches: toggles a switch or reconnects an MCP server. */
    setSwitch: (action: SwitchAction): Promise<SwitchPage> =>
      http.post<SwitchPage>(SWITCHES_PATH, action, { timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS }),
    /** GET /api/environments: lists live environment status rows. */
    getEnvironments: (signal?: AbortSignal): Promise<EnvironmentsPage> =>
      http.get<EnvironmentsPage>(
        ENVIRONMENTS_PATH,
        undefined,
        signal ? { signal, timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS } : { timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS },
      ),
    /** POST /api/environments/check: triggers a check, sign-in, start, or unlink action on an environment row. */
    checkEnvironment: (request: EnvActionRequest): Promise<EnvironmentsPage> =>
      http.post<EnvironmentsPage>(ENVIRONMENTS_CHECK_PATH, request, { timeoutMs: SETTINGS_ENV_CHECK_TIMEOUT_MS }),
    /** POST /api/usage/check: checks Claude account usage now. */
    checkUsage: (): Promise<UsageCheckReply> => http.post<UsageCheckReply>(USAGE_CHECK_PATH, {}),
    /** GET /api/waitlist: lists waitlists and membership state. */
    listWaitlists: (signal?: AbortSignal): Promise<Waitlists> =>
      http.get<Waitlists>(WAITLISTS_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/waitlist/{list}: joins a waitlist by id. */
    joinWaitlist: (list: string): Promise<WaitlistEntry> => http.put<WaitlistEntry>(waitlistPath(list), {}),
    /** GET /api/onboarding: reads live First Steps onboarding state. */
    getOnboarding: (signal?: AbortSignal): Promise<OnboardingStateResponse> =>
      http.get<OnboardingStateResponse>(ONBOARDING_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/onboarding/seed: idempotently seeds onboarding in `# Main`. */
    seedOnboarding: (): Promise<OnboardingSeedResponse> => http.post<OnboardingSeedResponse>(ONBOARDING_SEED_PATH, {}),
    /** POST /api/onboarding/steps/{step_id}: applies `ack`, `skip`, or `reset` to an onboarding step. */
    applyOnboardingStep: (stepId: OnboardingStepId, action: OnboardingStepAction): Promise<OnboardingStateResponse> =>
      http.post<OnboardingStateResponse>(onboardingStepPath(stepId), { action }),
    /** POST /api/onboarding/steps/{step_id}/open: opens an onboarding step in `# Main`. */
    openOnboardingStep: (stepId: OnboardingStepId): Promise<OnboardingOpenStepResponse> =>
      http.post<OnboardingOpenStepResponse>(onboardingStepOpenPath(stepId), {}),
    /** POST /api/onboarding/dismiss: dismisses the First Steps onboarding checklist. */
    dismissOnboarding: (): Promise<OnboardingStateResponse> => http.post<OnboardingStateResponse>(ONBOARDING_DISMISS_PATH, {}),
    /** GET /api/facts: reads known facts and trial rules, optionally filtered by Space. */
    getFacts: (query?: FactsQuery, signal?: AbortSignal): Promise<FactsPage> =>
      http.get<FactsPage>(
        FACTS_PATH,
        query?.spaceId !== undefined ? { spaceId: query.spaceId } : undefined,
        signal ? { signal } : undefined,
      ),
    /** GET /api/facts/forget?id=: previews records referencing a fact before forgetting it everywhere. */
    getFactForgetPreview: (id: string, signal?: AbortSignal): Promise<ForgetPreview> =>
      http.get<ForgetPreview>(FACT_FORGET_PATH, { id }, signal ? { signal } : undefined),
  };
}

export type SettingsClient = ReturnType<typeof createSettingsClient>;
