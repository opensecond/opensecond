import { createHealthClient } from "@opensecond/ext-health/api";
import type { OpenSecondHttp } from "../http";
import { toHostHttp } from "./hostHttp";

export function healthDataEndpoints(http: OpenSecondHttp) {
  const health = createHealthClient(toHostHttp(http));
  return {
    /** The phone's daily Health summaries, or why it has none to send. */
    send: health.uploadDaily,
  };
}
