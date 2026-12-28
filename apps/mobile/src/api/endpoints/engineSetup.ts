import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import type { OpenSecondHttp } from "../http";

export function engineSetupEndpoints(http: OpenSecondHttp) {
  const devices = createDevicesClient(http);
  return {
    /** POST /api/runners/{machine}/setup-engine: starts setting `engine` up on the device; answers the job. */
    start: devices.startEngineSetup,
    /** GET /api/runners/{machine}/setup-engine/{jobId}: how the job stands. */
    job: devices.getEngineSetup,
  };
}
