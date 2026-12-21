import type { OpenSecondHttp } from "../http";
import type { LiveActivityRegistration, PairingCode, PushAddress, Reply } from "../types";

export function deviceEndpoints(http: OpenSecondHttp) {
  return {
    /** This phone's push token (FCM on Android, APNs on an iPhone), so OpenSecond reaches it with the app closed. */
    registerPush(address: PushAddress): Promise<Reply> {
      return http.post<Reply>("/api/devices", address);
    },
    /** One of this iPhone's live activity tokens, on a server with `live_activities`: it then keeps the activities up to date. */
    registerLiveActivity(registration: LiveActivityRegistration): Promise<Reply> {
      return http.post<Reply>("/api/push/live-activity", registration);
    },
    /** You took this activity off the screen: the server shows it no more while its work goes on. */
    removeLiveActivity(activityKey: string): Promise<Reply> {
      return http.delete<Reply>("/api/push/live-activity", { query: { activityKey } });
    },
    /** A one-time code another device pairs with; only a signed-in device may ask for one. */
    newPairingCode(): Promise<PairingCode> {
      return http.post<PairingCode>("/api/auth/pair/new");
    },
    /** Signs a device out on the server (this one or another of yours). */
    revoke(device: number): Promise<Reply> {
      return http.post<Reply>("/api/settings", { authRevoke: device });
    },
  };
}
