export {
  ManifestValidationError,
  validateClientManifest,
  type ClientCapability,
  type ClientPlatform,
  type ClientPluginManifest,
  type ClientSlotKind,
  type ClientUiSlotDecl,
} from "./manifest";
export {
  createServiceToken,
  type ClientLifecycleEvent,
  type ClientNetworkLinkKind,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ServiceToken,
} from "./lifecycle";
export {
  createClientKernel,
  type ClientKernel,
  type ClientKernelOptions,
  type ClientPluginRecord,
  type ClientSlotEntry,
  type ClientSlotLoader,
  type LifecycleDispatchResult,
} from "./registry";
export {
  DEFAULT_PERF_BUFFER_CAPACITY,
  createClientPerfBuffer,
  type ClientPerfBuffer,
  type ClientPerfBufferOptions,
  type ClientPerfMeta,
  type ClientPerfMetaValue,
  type ClientPerfSample,
  type ClientPerfSnapshot,
  type ClientPerfSpanEnd,
  type ClientPerfSpanKind,
  type ClientPerfSummary,
} from "./perf";
