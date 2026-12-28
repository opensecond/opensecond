import { createAuthClient } from "@opensecond/client-api/endpoints/auth";
import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import type { OpenSecondHttp } from "../http";

export function deviceEndpoints(http: OpenSecondHttp) {
  const devices = createDevicesClient(http);
  const auth = createAuthClient(http);
  return {
    /** This phone's push token (FCM on Android, APNs on an iPhone), so OpenSecond reaches it with the app closed. */
    registerPush: devices.registerPush,
    /** One of this iPhone's live activity tokens, on a server with `live_activities`: it then keeps the activities up to date. */
    registerLiveActivity: devices.registerLiveActivity,
    /** You took this activity off the screen: the server shows it no more while its work goes on. */
    removeLiveActivity: devices.removeLiveActivity,
    /** A one-time code another device pairs with; only a signed-in device may ask for one. */
    newPairingCode: auth.mintPairingCode,
    /** Signs a device out on the server (this one or another of yours). */
    revoke: devices.revokeDevice,
  };
}
