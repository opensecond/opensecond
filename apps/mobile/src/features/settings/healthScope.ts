import type { IconName } from "@/ui";

export const HEALTH_SCOPE_TITLE = "What your assistant reads from Apple Health";

export const HEALTH_SCOPE_SUBTITLE = "Before Apple asks for permission, here is what daily Health sharing sends to your Home device.";

export interface HealthScopeItem {
  id: string;
  icon: IconName;
  title: string;
  detail: string;
}

/** Matches the read-only HealthKit types inspected on iOS in `modules/health/ios/HealthReader.swift`. */
export const HEALTH_SCOPE_ITEMS: readonly HealthScopeItem[] = [
  {
    id: "activity",
    icon: "pulse-outline",
    title: "Activity & workouts",
    detail: "Steps, active calories, exercise minutes, and workouts.",
  },
  {
    id: "sleep",
    icon: "moon-outline",
    title: "Sleep",
    detail: "Nightly sleep duration and sleep stages.",
  },
  {
    id: "heart",
    icon: "heart-outline",
    title: "Heart & recovery",
    detail: "Resting heart rate and heart rate variability (HRV).",
  },
  {
    id: "body",
    icon: "speedometer-outline",
    title: "Body measurements",
    detail: "Body weight entries.",
  },
];

export const HEALTH_SCOPE_PRIVACY_NOTES: readonly string[] = [
  "Read-only access: OpenSecond never writes, changes, or deletes anything in Apple Health.",
  "Only daily summaries are shared with your Home device, not raw continuous samples.",
  "You can turn Share Health off anytime here or in the Apple Health app.",
];

/** Shows the one-time HealthKit scope explanation sheet only when turning sharing on before it has been seen. */
export function shouldShowHealthScopeSheet(nextEnabled: boolean, alreadyExplained: boolean): boolean {
  return nextEnabled && !alreadyExplained;
}
