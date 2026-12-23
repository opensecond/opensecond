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
  EmberName,
  EmberNameReply,
  EnvironmentsPage,
  LoopReport,
  MacStatus,
  NoteSave,
  NoteSaved,
  NotesPage,
  OnboardingOpenStepResponse,
  OnboardingSeedResponse,
  OnboardingStateResponse,
  OnboardingStepAction,
  OnboardingStepId,
  OpenSecondState,
  Reply,
  RoomNotificationPage,
  RoomNotificationPatch,
  RoomTargetChange,
  RoomTargetPage,
  ScheduledPage,
  SettingsChange,
  SwitchAction,
  SwitchPage,
  WaitlistEntry,
  WhatsAppLink,
  WhatsAppRequest,
  WhatsAppState,
  WhatsAppSwitched,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, T60, enc } from "./types.ts";

export function createSettingsEndpoints(t: ApiTransport) {
  return {
    applySettings(change: SettingsChange): Promise<Reply & OpenSecondState> {
      return t.post<Reply & OpenSecondState>("settings", change, T30);
    },

    getEmberName(signal?: AbortSignal): Promise<EmberName> {
      return t.get<EmberName>("ember/name", undefined, { signal });
    },

    renameEmber(name: string | null): Promise<EmberNameReply> {
      return t.post<EmberNameReply>("ember/name", { name });
    },

    getRoomTarget(room: number, signal?: AbortSignal): Promise<RoomTargetPage> {
      return t.get<RoomTargetPage>(`rooms/${room}/target`, undefined, { signal });
    },

    setRoomTarget(room: number, change: RoomTargetChange): Promise<RoomTargetPage> {
      return t.post<RoomTargetPage>(`rooms/${room}/target`, change);
    },

    getRoomNotifications(room: number, signal?: AbortSignal): Promise<RoomNotificationPage> {
      return t.get<RoomNotificationPage>(`rooms/${room}/notifications`, undefined, { signal });
    },

    patchRoomNotifications(room: number, patch: RoomNotificationPatch): Promise<RoomNotificationPage> {
      return t.patch<RoomNotificationPage>(`rooms/${room}/notifications`, patch);
    },

    getSwitches(signal?: AbortSignal): Promise<SwitchPage> {
      return t.get<SwitchPage>("switches", undefined, { signal });
    },

    setSwitch(action: SwitchAction): Promise<SwitchPage> {
      return t.post<SwitchPage>("switches", action, T30);
    },

    getEnvironments(signal?: AbortSignal): Promise<EnvironmentsPage> {
      return t.get<EnvironmentsPage>("environments", undefined, { signal, ...T30 });
    },

    checkEnvironment(id: string, kind: string): Promise<EnvironmentsPage> {
      return t.post<EnvironmentsPage>("environments/check", { id, kind }, T60);
    },

    chromeAction(action: ChromeAction): Promise<ChromeReply> {
      return t.post<ChromeReply>("chrome", action);
    },

    getMacStatus(signal?: AbortSignal): Promise<MacStatus> {
      return t.get<MacStatus>("mac", undefined, { signal, timeoutMs: 10_000 });
    },

    lockMac(): Promise<Reply> {
      return t.post<Reply>("mac/lock", {}, { timeoutMs: 15_000 });
    },

    getWhatsApp(signal?: AbortSignal): Promise<WhatsAppState> {
      return t.get<WhatsAppState>("whatsapp", undefined, { signal });
    },

    whatsappAction(request: WhatsAppRequest): Promise<WhatsAppLink | WhatsAppSwitched | WhatsAppState> {
      return t.post<WhatsAppLink | WhatsAppSwitched | WhatsAppState>("whatsapp", request, T30);
    },

    joinWaitlist(list: string): Promise<WaitlistEntry> {
      return t.put<WaitlistEntry>(`waitlist/${enc(list)}`, undefined);
    },

    getLoopReport(signal?: AbortSignal): Promise<LoopReport> {
      return t.get<LoopReport>("loop", undefined, { signal });
    },

    listScheduled(signal?: AbortSignal): Promise<ScheduledPage> {
      return t.get<ScheduledPage>("scheduled", undefined, { signal });
    },

    getCalendar(from: string, to: string, signal?: AbortSignal): Promise<CalendarPage> {
      return t.get<CalendarPage>("calendar", { from, to }, { signal, ...T30 });
    },

    listNotes(signal?: AbortSignal): Promise<NotesPage> {
      return t.get<NotesPage>("notes", undefined, { signal });
    },

    saveNote(note: NoteSave): Promise<NoteSaved> {
      return t.post<NoteSaved>("notes", note);
    },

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

    getOnboarding(signal?: AbortSignal): Promise<OnboardingStateResponse> {
      return t.get<OnboardingStateResponse>("onboarding", undefined, signal);
    },

    seedOnboarding(): Promise<OnboardingSeedResponse> {
      return t.post<OnboardingSeedResponse>("onboarding/seed");
    },

    openOnboardingStep(stepId: OnboardingStepId): Promise<OnboardingOpenStepResponse> {
      return t.post<OnboardingOpenStepResponse>(`onboarding/steps/${enc(stepId)}/open`);
    },

    applyOnboardingStepAction(stepId: OnboardingStepId, action: OnboardingStepAction): Promise<OnboardingStateResponse> {
      return t.post<OnboardingStateResponse>(`onboarding/steps/${enc(stepId)}`, { action });
    },

    dismissOnboarding(): Promise<OnboardingStateResponse> {
      return t.post<OnboardingStateResponse>("onboarding/dismiss");
    },
  };
}

export type SettingsEndpoints = ReturnType<typeof createSettingsEndpoints>;
