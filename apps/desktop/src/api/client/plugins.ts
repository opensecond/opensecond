import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import { createPluginsClient } from "@opensecond/client-api/endpoints/plugins";
import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type {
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

    getHealthPluginSummary(signal?: AbortSignal): Promise<HealthPluginSummaryResponse> {
      return t.get<HealthPluginSummaryResponse>("plugins/health/summary", undefined, signal);
    },

    updateHealthPluginConfig(request: HealthConfigUpdateRequest): Promise<HealthConfigView> {
      return t.post<HealthConfigView>("plugins/health/config", request);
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
