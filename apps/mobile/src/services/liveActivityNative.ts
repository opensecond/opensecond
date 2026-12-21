import { liveActivityModule as native } from "../../modules/live-activity";
import { apnsEnvironment } from "@/push/native";
import type { LiveActivityPlatform } from "./liveActivity";

// ActivityKit behind LiveActivityPlatform. Where the module isn't (Android, the web, an older build) there are no live
// activities, and every call does nothing.

export const activityKit: LiveActivityPlatform = {
  enabled: () => native?.areActivitiesEnabled() ?? false,
  watch({ onStartToken, onToken, onDismissed }) {
    if (!native) return;
    native.addListener("onPushToStartToken", ({ token }) => onStartToken(token));
    native.addListener("onPushToken", ({ key, token }) => onToken(key, token));
    native.addListener("onDismissed", ({ key }) => onDismissed(key));
    native.watch();
  },
  shown: () => native?.activities() ?? [],
  show: async (attributes, content) => (native ? native.startOrUpdateActivity(JSON.stringify(attributes), JSON.stringify(content)) : false),
  end: async (key, content, keepSeconds) => native?.endActivity(key, content && JSON.stringify(content), keepSeconds),
  endAll: async () => native?.endAllActivities(),
  env: apnsEnvironment,
};
