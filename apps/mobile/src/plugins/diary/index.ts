import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID, createDiaryExtension } from "@opensecond/ext-diary";
import { createElement, lazy } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyDiaryScreen = lazy(async () => {
  const { DiaryScreen } = await import("@/features/diary/DiaryScreen");
  return { default: DiaryScreen };
});

const LazyQuickNoteScreen = lazy(async () => {
  const { QuickNoteScreen } = await import("@/features/diary/QuickNoteScreen");
  return { default: QuickNoteScreen };
});

function isDiaryScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Diary">["navigation"]; route: RootScreenProps<"Diary">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context && context.navigation && context.route);
}

const DiaryNotesSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isDiaryScreenProps(context)) return null;
  return createElement(LazyDiaryScreen, { navigation: context.navigation, route: context.route });
};

const DiaryRouteView: MobilePluginRouteComponent = ({ navigation, route }) => {
  if (!navigation || !route) return null;
  return createElement(LazyDiaryScreen, {
    navigation: navigation as RootScreenProps<"Diary">["navigation"],
    route: route as RootScreenProps<"Diary">["route"],
  });
};

const QuickNoteRouteView: MobilePluginRouteComponent = ({ navigation, route, params }) => {
  if (!navigation || !route || typeof route !== "object") return null;
  const resolvedRoute = params === undefined || ("params" in route && route.params === params) ? route : { ...route, params };
  return createElement(LazyQuickNoteScreen, {
    navigation: navigation as RootScreenProps<"QuickNote">["navigation"],
    route: resolvedRoute as RootScreenProps<"QuickNote">["route"],
  });
};

export const diaryPlugin: ClientPlugin = createDiaryExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Personal notes, quick capture, and offline diary outbox.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "sidebar_section",
        slotId: "diary-notes",
        title: "Diary",
        route: DIARY_ROUTE_ID,
        priority: 70,
      },
    ],
    routes: [
      {
        routeId: DIARY_ROUTE_ID,
        title: "Diary",
        presentation: "screen",
      },
      {
        routeId: QUICK_NOTE_ROUTE_ID,
        title: "Quick note",
        presentation: "modal",
      },
    ],
  },
  slots: [
    {
      slotId: "diary-notes",
      loader: async () => ({ default: DiaryNotesSlot }),
    },
  ],
  routeLoaders: {
    [DIARY_ROUTE_ID]: async () => ({ default: DiaryRouteView }),
    [QUICK_NOTE_ROUTE_ID]: async () => ({ default: QuickNoteRouteView }),
  },
  onForeground(ctx) {
    ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
  },
  onNetworkChange(ctx) {
    ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const diaryManifest: ClientPluginManifest = diaryPlugin.manifest;
