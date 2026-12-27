export { PluginErrorBoundary, type PluginErrorBoundaryProps } from "./PluginErrorBoundary.tsx";
export { PluginSlot, type PluginSlotProps } from "./PluginSlot.tsx";
export {
  DESKTOP_PERF_TOKEN,
  DESKTOP_STORE_TOKEN,
  bindDesktopKernelLifecycle,
  createDesktopKernel,
  desktopKernel,
  dispatchDesktopLifecycle,
  resetDesktopKernelForTests,
  toDesktopNetworkLink,
  type BindDesktopKernelLifecycleOptions,
  type CreateDesktopKernelOptions,
  type DesktopServices,
} from "./kernel.ts";
export {
  clearPluginSlotRegistry,
  getPluginRegistryVersion,
  getPluginSlotComponent,
  hasPluginSlotComponent,
  registerBuiltInPluginSlots,
  registerPluginSlotComponent,
  subscribePluginRegistry,
  unregisterPluginSlotComponent,
  type PluginSlotComponentProps,
  type PluginSlotLoader,
} from "./registry.ts";
