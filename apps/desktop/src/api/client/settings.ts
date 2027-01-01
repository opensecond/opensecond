import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import { createNotesClient } from "@opensecond/client-api/endpoints/notes";
import { createRoomNotificationsClient } from "@opensecond/client-api/endpoints/roomNotifications";
import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import { createStateClient } from "@opensecond/client-api/endpoints/state";
import { createScheduledClient } from "@opensecond/client-api/endpoints/scheduled";
import { parseSse } from "../sse.ts";
import type {
  BrowserInfo,
  BrowserInput,
  BrowserSession,
  CalendarPage,
  ChromeAction,
  ChromeReply,
  DarkEvent,
  DarkRoom,
  EnvironmentsPage,
  Reply,
  WhatsAppLink,
  WhatsAppRequest,
  WhatsAppState,
  WhatsAppSwitched,
} from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { T30 } from "./types.ts";

export function createSettingsEndpoints(t: ApiTransport) {
  const http = toOpenSecondHttp(t);
  const roomNotifications = createRoomNotificationsClient(http);
  const settings = createSettingsClient(http);
  const state = createStateClient(http);
  const devices = createDevicesClient(http);
  const notes = createNotesClient(http);
  const scheduled = createScheduledClient(http);
  return {
    applySettings: settings.apply,
    getEmberName: settings.getEmberName,
    renameEmber: settings.renameEmber,
    getRoomTarget: settings.getRoomTarget,
    setRoomTarget: settings.setRoomTarget,

    getRoomNotifications: roomNotifications.get,
    patchRoomNotifications: roomNotifications.patch,

    getSwitches: settings.getSwitches,
    setSwitch: settings.setSwitch,
    getEnvironments: settings.getEnvironments,

    checkEnvironment(id: string, kind: string): Promise<EnvironmentsPage> {
      return settings.checkEnvironment({ id, kind });
    },

    chromeAction(action: ChromeAction): Promise<ChromeReply> {
      return t.post<ChromeReply>("chrome", action);
    },

    getMacStatus: devices.getMacStatus,
    lockMac: devices.lockMac,

    getWhatsApp(signal?: AbortSignal): Promise<WhatsAppState> {
      return t.get<WhatsAppState>("whatsapp", undefined, { signal });
    },

    whatsappAction(request: WhatsAppRequest): Promise<WhatsAppLink | WhatsAppSwitched | WhatsAppState> {
      return t.post<WhatsAppLink | WhatsAppSwitched | WhatsAppState>("whatsapp", request, T30);
    },

    joinWaitlist: settings.joinWaitlist,
    getLoopReport: state.loopReport,
    listScheduled: scheduled.listScheduled,

    getCalendar(from: string, to: string, signal?: AbortSignal): Promise<CalendarPage> {
      return t.get<CalendarPage>("calendar", { from, to }, { signal, ...T30 });
    },

    listNotes: notes.list,
    saveNote: notes.save,

    getDarkRoom(signal?: AbortSignal): Promise<DarkRoom> {
      return t.get<DarkRoom>("dark", undefined, { signal });
    },

    clearDarkRoom(): Promise<Reply> {
      return t.del<Reply>("dark");
    },

    async streamDarkMessage(text: string, options: { signal?: AbortSignal; onEvent: (evt: DarkEvent) => void }): Promise<void> {
      const res = await t.request("/api/dark", {
        method: "POST",
        headers: { Accept: "text/event-stream", "Content-Type": "application/json" },
        body: JSON.stringify({ text }),
        signal: options.signal,
        timeoutMs: 120_000,
      });
      if (!res.ok || !res.body) {
        throw await t.readError(res);
      }
      for await (const msg of parseSse(res.body, { signal: options.signal })) {
        try {
          const evt = JSON.parse(msg.data) as DarkEvent;
          options.onEvent(evt);
        } catch {
          // Ignore malformed dark frame
        }
      }
    },

    browserSession(device: string): Promise<BrowserSession> {
      return t.get<BrowserSession>("browser/session", { device });
    },

    browserInput(input: BrowserInput): Promise<BrowserInfo> {
      return t.post<BrowserInfo>("browser/input", input);
    },

    async browserUpload(data: Blob | Uint8Array | ArrayBuffer, name: string): Promise<BrowserInfo> {
      const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
      const res = await t.request("/api/browser/upload", {
        method: "POST",
        query: { name },
        headers: { Accept: "application/json", "Content-Type": "application/octet-stream" },
        body: body as BodyInit,
        timeoutMs: 120_000,
      });
      if (!res.ok) throw await t.readError(res);
      return (await res.json()) as BrowserInfo;
    },

    async fetchBrowserFrame(signal?: AbortSignal): Promise<Blob | null> {
      const res = await t.request("/api/browser/frame.jpg", {
        method: "GET",
        headers: { "Cache-Control": "no-store" },
        signal,
        timeoutMs: 10_000,
      });
      if (res.status === 404) return null;
      if (!res.ok) throw await t.readError(res);
      return res.blob();
    },

    getOnboarding: settings.getOnboarding,
    seedOnboarding: settings.seedOnboarding,
    openOnboardingStep: settings.openOnboardingStep,
    applyOnboardingStepAction: settings.applyOnboardingStep,
    dismissOnboarding: settings.dismissOnboarding,
  };
}

export type SettingsEndpoints = ReturnType<typeof createSettingsEndpoints>;
