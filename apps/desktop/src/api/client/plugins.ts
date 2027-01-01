import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import { createPluginsClient } from "@opensecond/client-api/endpoints/plugins";
import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type {
  BriefingsConfigUpdateRequest,
  BriefingsConfigView,
  BriefingsDigestGenerateRequest,
  BriefingsDigestResponse,
  BriefingsSummaryResponse,
  DarkConfigUpdateRequest,
  DarkConfigView,
  DarkSummaryResponse,
  FocusConfigUpdate,
  FocusConfigView,
  FocusFrameActionRequest,
  FocusRoomStateResponse,
  FocusStepMutationRequest,
  FocusSummaryResponse,
  HealthConfigUpdateRequest,
  HealthConfigView,
  HealthPluginSummaryResponse,
  JisrConfigUpdateRequest,
  JisrConfigView,
  JisrStatusResponse,
  LabLabel,
  LabLabelRequest,
  LabReplay,
  LabReplayRequest,
  LabScoreboard,
  LabTrace,
  LabTraceQuery,
  PerceiveAnalyzeRequest,
  PerceiveAnalyzeResponse,
  PerceiveCalibrationReloadRequest,
  PerceiveCalibrationReloadResponse,
  PerceiveConfigUpdateRequest,
  PerceiveConfigView,
  PerceiveDecisionsQuery,
  PerceiveDecisionsResponse,
  PerceiveFeedbackRequest,
  PerceiveFeedbackResponse,
  PerceiveGrammarResponse,
  PerceiveProbeResponse,
  PerceiveSummaryResponse,
  WakeConfigUpdate,
  WakeConfigView,
  WakeFitApplyRequest,
  WakeFitApplyResponse,
  WakeFitResponse,
  WakeReceiptsResponse,
  WakeSummaryResponse,
  WakeWindowQuery,
} from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export function createPluginsEndpoints(t: ApiTransport) {
  const http = toOpenSecondHttp(t);
  const plugins = createPluginsClient(http);
  const settings = createSettingsClient(http);
  const devices = createDevicesClient(http);
  return {
    getPlugins: plugins.list,
    setBuiltinPluginEnabled: plugins.setBuiltinEnabled,

    getFocusState(room = 1, signal?: AbortSignal): Promise<FocusRoomStateResponse> {
      return t.get<FocusRoomStateResponse>("plugins/focus/state", { room }, signal);
    },

    getFocusSummary(signal?: AbortSignal): Promise<FocusSummaryResponse> {
      return t.get<FocusSummaryResponse>("plugins/focus/summary", undefined, signal);
    },

    mutateFocusFrame(request: FocusFrameActionRequest): Promise<FocusRoomStateResponse> {
      return t.post<FocusRoomStateResponse>("plugins/focus/frames", request);
    },

    mutateFocusStep(request: FocusStepMutationRequest): Promise<FocusRoomStateResponse> {
      return t.post<FocusRoomStateResponse>("plugins/focus/steps", request);
    },

    /** Turns Focus on or off; answers with its reading status. */
    setFocusConfig(update: FocusConfigUpdate): Promise<FocusConfigView> {
      return t.put<FocusConfigView>("plugins/focus/config", update);
    },

    /** What stays on this computer: local-only chats, sources and rooms. A server a release behind answers 404. */
    getIntakePrivacy: settings.getIntakePrivacy,

    /** Replaces the fields given (the rest stay as saved) and answers with the whole list. */
    setIntakePrivacy: settings.setIntakePrivacy,

    /** How the built-in services (Focus, Memory, Guided Setup) run. */
    getBuiltinAi: settings.getBuiltinAi,

    setBuiltinAi: settings.setBuiltinAi,

    /** Tests `update` when given (unsaved values), else the saved setting. */
    testBuiltinAi: settings.testBuiltinAi,

    /** Hands the hut the account sign-in token for Ember Lite (`null` on sign-out); the hut keeps it in memory. */
    putLiteToken: settings.putLiteToken,

    startEngineSetup: devices.startEngineSetup,
    getEngineSetup: devices.getEngineSetup,

    getBriefingsSummary(signal?: AbortSignal): Promise<BriefingsSummaryResponse> {
      return t.get<BriefingsSummaryResponse>("plugins/briefings/summary", undefined, signal);
    },

    updateBriefingsConfig(request: BriefingsConfigUpdateRequest): Promise<BriefingsConfigView> {
      return t.post<BriefingsConfigView>("plugins/briefings/config", request);
    },

    generateBriefingsDigest(request: BriefingsDigestGenerateRequest): Promise<BriefingsDigestResponse> {
      return t.post<BriefingsDigestResponse>("plugins/briefings/digests", request);
    },

    getHealthPluginSummary(signal?: AbortSignal): Promise<HealthPluginSummaryResponse> {
      return t.get<HealthPluginSummaryResponse>("plugins/health/summary", undefined, signal);
    },

    updateHealthPluginConfig(request: HealthConfigUpdateRequest): Promise<HealthConfigView> {
      return t.post<HealthConfigView>("plugins/health/config", request);
    },

    getDarkPluginSummary(signal?: AbortSignal): Promise<DarkSummaryResponse> {
      return t.get<DarkSummaryResponse>("plugins/dark/summary", undefined, signal);
    },

    updateDarkPluginConfig(request: DarkConfigUpdateRequest): Promise<DarkConfigView> {
      return t.post<DarkConfigView>("plugins/dark/config", request);
    },

    /** Developer mode's Lab: the gates' receipts in the window (`GET /api/lab/trace`). */
    getLabTrace(query: LabTraceQuery = {}, signal?: AbortSignal): Promise<LabTrace> {
      return t.get<LabTrace>("lab/trace", { ...query }, signal && { signal });
    },

    labelLabReceipt(request: LabLabelRequest): Promise<LabLabel> {
      return t.post<LabLabel>("lab/labels", request);
    },

    getLabScoreboard(days?: number, signal?: AbortSignal): Promise<LabScoreboard> {
      return t.get<LabScoreboard>("lab/scoreboard", { days }, signal && { signal });
    },

    /** Re-decides the window under candidate thresholds; nothing live changes. */
    replayLab(request: LabReplayRequest): Promise<LabReplay> {
      return t.post<LabReplay>("lab/replay", request);
    },

    getPerceivePluginSummary(signal?: AbortSignal): Promise<PerceiveSummaryResponse> {
      return t.get<PerceiveSummaryResponse>("plugins/perceive/summary", undefined, signal && { signal });
    },

    updatePerceivePluginConfig(request: PerceiveConfigUpdateRequest): Promise<PerceiveConfigView> {
      return t.post<PerceiveConfigView>("plugins/perceive/config", request);
    },

    probePerceivePlugin(signal?: AbortSignal): Promise<PerceiveProbeResponse> {
      return t.get<PerceiveProbeResponse>("plugins/perceive/probe", undefined, signal && { signal });
    },

    reloadPerceiveCalibration(request: PerceiveCalibrationReloadRequest = {}): Promise<PerceiveCalibrationReloadResponse> {
      return t.post<PerceiveCalibrationReloadResponse>("plugins/perceive/calibration/reload", request);
    },

    getPerceiveDecisions(query?: PerceiveDecisionsQuery, signal?: AbortSignal): Promise<PerceiveDecisionsResponse> {
      return t.get<PerceiveDecisionsResponse>("plugins/perceive/decisions", query && { ...query }, signal && { signal });
    },

    analyzePerceive(request: PerceiveAnalyzeRequest): Promise<PerceiveAnalyzeResponse> {
      return t.post<PerceiveAnalyzeResponse>("plugins/perceive/analyze", request);
    },

    submitPerceiveFeedback(request: PerceiveFeedbackRequest): Promise<PerceiveFeedbackResponse> {
      return t.post<PerceiveFeedbackResponse>("plugins/perceive/feedback", request);
    },

    getPerceiveGrammar(signal?: AbortSignal): Promise<PerceiveGrammarResponse> {
      return t.get<PerceiveGrammarResponse>("plugins/perceive/grammar", undefined, signal && { signal });
    },

    getWakeSummary(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeSummaryResponse> {
      return t.get<WakeSummaryResponse>("plugins/wake/summary", query && { ...query }, signal && { signal });
    },

    getWakeReceipts(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeReceiptsResponse> {
      return t.get<WakeReceiptsResponse>("plugins/wake/receipts", query && { ...query }, signal && { signal });
    },

    getWakeFit(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeFitResponse> {
      return t.get<WakeFitResponse>("plugins/wake/fit", query && { ...query }, signal && { signal });
    },

    applyWakeFit(request: WakeFitApplyRequest = {}): Promise<WakeFitApplyResponse> {
      return t.post<WakeFitApplyResponse>("plugins/wake/fit/apply", request);
    },

    updateWakeConfig(request: WakeConfigUpdate): Promise<WakeConfigView> {
      return t.post<WakeConfigView>("plugins/wake/config", request);
    },

    getJisrPluginStatus(signal?: AbortSignal): Promise<JisrStatusResponse> {
      return t.get<JisrStatusResponse>("plugins/jisr/status", undefined, signal && { signal });
    },

    updateJisrPluginConfig(request: JisrConfigUpdateRequest): Promise<JisrConfigView> {
      return t.post<JisrConfigView>("plugins/jisr/config", request);
    },

    getExternalPlugins: plugins.listExternal,
    installExternalPlugin: plugins.installExternal,
    approveExternalPlugin: plugins.approveExternal,
    updateExternalPlugin: plugins.updateExternal,
    probeExternalPlugin: plugins.probeExternal,
    deleteExternalPlugin: plugins.deleteExternal,
    proxyExternalPlugin: plugins.proxyExternal,
  };
}

export type PluginsEndpoints = ReturnType<typeof createPluginsEndpoints>;
