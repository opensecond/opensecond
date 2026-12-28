import { createDevicesClient } from "@opensecond/client-api/endpoints/devices";
import type { OpenSecondHttp } from "../http";
import type { MachinesPage } from "../types";

export function machineEndpoints(http: OpenSecondHttp) {
  const devices = createDevicesClient(http);
  return {
    /**
     * GET /api/machines: each runner machine's latest sample; a server on older code answers 404. Without `history`
     * (`?history=0`) the server leaves each machine's day of 5-minute points out, and they come back empty here.
     */
    list(signal?: AbortSignal, options: { history?: boolean } = {}): Promise<MachinesPage> {
      return devices.listMachines(options, signal);
    },
  };
}
