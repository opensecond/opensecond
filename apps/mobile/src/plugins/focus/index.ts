import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { FOCUS_ROUTE_ID, createFocusExtension } from "@opensecond/ext-focus";
import type { FocusMobileNavigationTarget } from "@opensecond/ext-focus/mobile";
import { createElement, lazy, useCallback, useMemo } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

function navigateFocusTarget(
  navigation: { navigate: RootScreenProps<"Focus">["navigation"]["navigate"] },
  target: FocusMobileNavigationTarget,
): void {
  if (target.kind === "account") navigation.navigate("Account");
  else if (target.kind === "focus") navigation.navigate("Focus");
  else navigation.navigate("SettingsGroup", { group: target.group, ...(target.focus ? { focus: target.focus } : {}) });
}

const LazyFocusSettingsRow = lazy(async () => {
  const [{ FocusSettingsRow }, { useNavigation }, { useFocusConfig, useSetFocusConfig }, { useFocusMobileUiKit }] = await Promise.all([
    import("@opensecond/ext-focus/mobile"),
    import("@react-navigation/native"),
    import("@/state/queries"),
    import("../mobileHostUiKit"),
  ]);
  function FocusSettingsRowAdapter({ group }: { readonly group?: string }) {
    const ui = useFocusMobileUiKit();
    const navigation = useNavigation<RootScreenProps<"Focus">["navigation"]>();
    const config = useFocusConfig();
    const turnOn = useSetFocusConfig();
    const onNavigate = useCallback((target: FocusMobileNavigationTarget) => navigateFocusTarget(navigation, target), [navigation]);
    return createElement(FocusSettingsRow, {
      ui,
      group,
      config,
      turnOn,
      onNavigate,
    });
  }
  return { default: FocusSettingsRowAdapter };
});

const LazyFocusRouteView = lazy(async () => {
  const [
    { FocusScreen },
    { useNavigation },
    Haptics,
    { accountConfig },
    { inBackground },
    { useFocusConfig, useSetFocusConfig },
    { createMobileHostUi },
    { toMobileHostNavigation, useFocusMobileUiKit },
  ] = await Promise.all([
    import("@opensecond/ext-focus/mobile"),
    import("@react-navigation/native"),
    import("expo-haptics"),
    import("@/config/account"),
    import("@/log"),
    import("@/state/queries"),
    import("../hostUi"),
    import("../mobileHostUiKit"),
  ]);
  function FocusRouteAdapter() {
    const ui = useFocusMobileUiKit();
    const navigation = useNavigation<RootScreenProps<"Focus">["navigation"]>();
    const config = useFocusConfig();
    const save = useSetFocusConfig();
    const hostUi = useMemo(() => createMobileHostUi(), []);
    const hostNavigation = useMemo(() => toMobileHostNavigation(navigation), [navigation]);
    const onNavigate = useCallback((target: FocusMobileNavigationTarget) => navigateFocusTarget(navigation, target), [navigation]);
    const onHapticSelect = useCallback(() => {
      inBackground(Haptics.selectionAsync(), "Focus: toggle");
    }, []);
    return createElement(FocusScreen, {
      ui,
      config,
      save,
      hasAccount: accountConfig !== null,
      onNavigate,
      navigation: hostNavigation,
      onHapticSelect,
      hostUi,
    });
  }
  return { default: FocusRouteAdapter };
});

const FocusSettingsRowSlot: MobilePluginSlotComponent = (props) => {
  if (props.context?.group !== "connections") return null;
  return createElement(LazyFocusSettingsRow, { group: "connections" });
};

const FocusRouteView: MobilePluginRouteComponent = () => createElement(LazyFocusRouteView);

export const focusPlugin: ClientPlugin = createFocusExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Focus stack prioritization and reading model settings.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "settings_panel",
        slotId: "focus-settings-row",
        title: "Focus",
        route: FOCUS_ROUTE_ID,
        priority: 50,
      },
    ],
    routes: [
      {
        routeId: FOCUS_ROUTE_ID,
        title: "Focus",
        presentation: "screen",
      },
    ],
  },
  slots: [
    {
      slotId: "focus-settings-row",
      loader: async () => ({ default: FocusSettingsRowSlot }),
    },
  ],
  routeLoader: async () => ({ default: FocusRouteView }),
  onForeground(ctx) {
    ctx.getService(MOBILE_API_TOKEN);
  },
  onServerChange(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const focusManifest: ClientPluginManifest = focusPlugin.manifest;
