export { PluginErrorBoundary, type PluginErrorBoundaryProps } from "./PluginErrorBoundary.tsx";
export { PluginSlot, type PluginSlotProps } from "./PluginSlot.tsx";
export {
  DESKTOP_PERF_TOKEN,
  DESKTOP_STORE_TOKEN,
  bindDesktopKernelLifecycle,
  createDesktopHostHttp,
  createDesktopHostNavigation,
  createDesktopHostStorage,
  createDesktopKernel,
  desktopKernel,
  dispatchDesktopLifecycle,
  getDesktopHostHttpForClient,
  registerDesktopExtensions,
  resetDesktopKernelForTests,
  toDesktopNetworkLink,
  type BindDesktopKernelLifecycleOptions,
  type CreateDesktopKernelOptions,
  type DesktopHttpSource,
  type DesktopServices,
} from "./kernel.ts";
export {
  getDesktopKernel,
  getDesktopKernelVersion,
  isDesktopKernelBoundToStore,
  markDesktopKernelBoundStore,
  notifyDesktopKernelChange,
  setDesktopKernel,
  subscribeDesktopKernel,
} from "./kernelRef.ts";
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
