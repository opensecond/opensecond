// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, HostHttpClient } from "@opensecond/client-kernel";
import {
  DIARY_DESKTOP_ACTIVATION_EVENTS,
  DIARY_DESKTOP_ROUTES,
  DIARY_DESKTOP_ROUTE_IDS,
  DIARY_PAGE_ROUTE_ID,
  DIARY_PLUGIN_ID,
  DIARY_QUICK_NOTE_ROUTE_ID,
  createDiaryDesktopManifest,
  type DiaryDesktopRouteId,
} from "@opensecond/ext-diary/manifest";
import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

export {
  DIARY_DESKTOP_ACTIVATION_EVENTS,
  DIARY_DESKTOP_ROUTES,
  DIARY_DESKTOP_ROUTE_IDS,
  DIARY_PAGE_ROUTE_ID,
  DIARY_PLUGIN_ID,
  DIARY_QUICK_NOTE_ROUTE_ID,
  createDiaryDesktopManifest,
  type DiaryDesktopRouteId,
};

const DIARY_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(DIARY_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Diary plugin is registered and currently enabled on the active Desktop kernel. */
export function isDiaryPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(DIARY_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Diary plugin. */
export function isDiaryExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && DIARY_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Diary extension route only when the Diary plugin is enabled; returns whether navigation occurred. */
export function navigateToDiaryRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: DiaryDesktopRouteId = DIARY_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isDiaryPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}

/**
 * Registers `@opensecond/ext-diary` lazily on `kernel`.
 * `@opensecond/ext-diary/plugin` and Desktop diary views are ONLY fetched via dynamic import when activated.
 */
export function registerDiaryDesktopPlugin(kernel: ClientKernel, getHttp: () => HostHttpClient | undefined): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === DIARY_PLUGIN_ID)) {
    return false;
  }
  const manifest = createDiaryDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createDiaryExtension } = await import("@opensecond/ext-diary/plugin");
    return createDiaryExtension({
      manifest,
      getHttp,
      routeLoaders: {
        [DIARY_PAGE_ROUTE_ID]: () => import("./DesktopDiaryPage.tsx"),
        [DIARY_QUICK_NOTE_ROUTE_ID]: () => import("./DesktopQuickNote.tsx").then((m) => ({ default: m.DesktopQuickNoteView })),
      },
    });
  });
}
