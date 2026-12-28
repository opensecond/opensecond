export { HEALTH_PLUGIN_ID, createHealthManifest } from "./manifest";
export { createHealthClient, type HealthClient } from "./api";
export { formatHealthExerciseLabel, formatHealthStepsLabel, hasTodayHealthActivity } from "./model";
export { createHealthSummaryStore, type HealthSummarySnapshot, type HealthSummaryStore } from "./store";
export { createHealthExtension, type HealthExtensionAdapters, type HealthExtensionSlotRegistration } from "./plugin";
export {
  HEALTH_VIEW_ACTIONS,
  buildHealthSettingsView,
  buildHealthSidebarView,
  createHealthDeclarativeViewProvider,
  type HealthDeclarativeViewProviderOptions,
  type HealthViewActionId,
  type HealthViewState,
  type HealthViewSurface,
} from "./view";
