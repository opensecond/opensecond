import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type { OpenSecondHttp } from "../http";

export function themeEndpoints(http: OpenSecondHttp) {
  const settings = createSettingsClient(http);
  return {
    /** GET /api/theme: your choice, its tokens and contrast, every preset. */
    get: settings.getTheme,
    /** POST /api/theme: saves the change and answers the page; a bad preset, appearance or hex is a 400. */
    set: settings.setTheme,
    /** The same answer for a custom accent, nothing saved: its contrast while you type. */
    preview: settings.previewTheme,
  };
}
