import { createBrowserClient } from "@opensecond/ext-browser/api";
import type { OpenSecondHttp } from "../http";
import type { BrowserInfo } from "../types";
import { toHostHttp } from "./hostHttp";

export function browserEndpoints(http: OpenSecondHttp) {
  const browser = createBrowserClient(toHostHttp(http));
  return {
    /** The live view's address and credentials: view-only, or control once this device took over. */
    session: browser.session,
    /** Take over, hand back, and the toolbar (back, go, tabs). */
    input: browser.input,
    /** A file for the page's upload field, when the page asked for one (state.browser.fileRequest). */
    upload(file: string, name: string): Promise<BrowserInfo> {
      return http.json<BrowserInfo>("/api/browser/upload", { query: { name }, file, timeoutMs: 120_000 });
    },
    /** The latest frame while OpenSecond drives (refreshed at most every 5 s); `t` keeps caches out of it. */
    frameSource(t: number) {
      return http.fileSource(`/api/browser/frame.jpg?t=${t}`);
    },
  };
}
