import { createCloudVmClient } from "@opensecond/ext-cloud-vm/api";
import type { OpenSecondHttp } from "../http";
import { toHostHttp } from "./hostHttp";

export function cloudVmEndpoints(http: OpenSecondHttp) {
  return createCloudVmClient(toHostHttp(http));
}
