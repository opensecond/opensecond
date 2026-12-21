import { requireOptionalNativeModule, type NativeModule } from "expo";

// The app's live activities (ios/LiveActivityModule.swift): on an iPhone only, null elsewhere (Android, the web, a build
// without the module). On an iPhone without ActivityKit every call answers as if live activities were off.

type LiveActivityEvents = {
  /** The token the server starts activities on this iPhone with (iOS 17.2 and later), in hex. */
  onPushToStartToken: (event: { token: string }) => void;
  /** The token the server updates one activity with, in hex; it can change while the activity goes on. */
  onPushToken: (event: { key: string; token: string }) => void;
  /** You swiped the activity away. */
  onDismissed: (event: { key: string }) => void;
};

declare class OpenSecondLiveActivity extends NativeModule<LiveActivityEvents> {
  /** Whether this iPhone has live activities and they are on for the app. */
  areActivitiesEnabled(): boolean;
  /** Starts sending the events: the tokens there are at once, then each change. */
  watch(): void;
  /** The keys (`task-12`, `room-3`) of the activities on the screen now, the ones the server started among them. */
  activities(): string[];
  /**
   * Shows `state` in the activity of `attributes` (both the JSON the server's pushes carry), starting it when there is
   * none: only while the app is in front. False when the system refused.
   */
  startOrUpdateActivity(attributes: string, state: string): Promise<boolean>;
  /** Ends an activity with a last `state` (null: as it was), leaving it on the Lock Screen for `keepSeconds`. */
  endActivity(key: string, state: string | null, keepSeconds: number): Promise<void>;
  /** Ends every activity at once and takes them off the screen. */
  endAllActivities(): Promise<void>;
  /** The latest push-to-start token, or null. */
  pushToStartToken(): Promise<string | null>;
  /** The latest push token of one activity, or null. */
  pushToken(key: string): Promise<string | null>;
}

export const liveActivityModule = requireOptionalNativeModule<OpenSecondLiveActivity>("OpenSecondLiveActivity");
