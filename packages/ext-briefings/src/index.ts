export { BRIEFINGS_PLUGIN_ID, createBriefingsManifest } from "./manifest";
export { createBriefingsClient, type BriefingsClient } from "./api";
export {
  countBriefingsPendingReviews,
  formatBriefingsActivePrepsLabel,
  formatBriefingsDigestKindLabel,
  formatBriefingsLastNightlyLabel,
  formatBriefingsPrepSubtitle,
  formatBriefingsSidebarStatusLabel,
  hasActiveBriefingsPreps,
} from "./model";
export { createBriefingsSummaryStore, type BriefingsSummarySnapshot, type BriefingsSummaryStore } from "./store";
export { createBriefingsExtension, type BriefingsExtensionAdapters, type BriefingsExtensionSlotRegistration } from "./plugin";
export {
  BRIEFINGS_VIEW_ACTIONS,
  buildBriefingsSettingsView,
  buildBriefingsSidebarView,
  createBriefingsDeclarativeViewProvider,
  type BriefingsDeclarativeViewProviderOptions,
  type BriefingsViewActionId,
  type BriefingsViewState,
  type BriefingsViewSurface,
} from "./view";
