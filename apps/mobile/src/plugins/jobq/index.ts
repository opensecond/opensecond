import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { JOBQ_BOARD_ROUTE_ID, JOBQ_PLUGIN_ID, createJobqMobileManifest } from "@opensecond/ext-jobq/manifest";
import type { JobqMobileUiKit } from "@opensecond/ext-jobq/mobile";
import { createElement, lazy } from "react";
import { HOST_HTTP_TOKEN, type MobilePluginRouteComponent } from "../tokens";

const LazyJobqMobileScreen = lazy(async () => {
  const [{ JobqBoardScreen }, RN, { mobileKernel }] = await Promise.all([
    import("@opensecond/ext-jobq/mobile"),
    import("react-native"),
    import("../kernel"),
  ]);

  function buildUiKit(): JobqMobileUiKit {
    return {
      ScrollView: ({ children, contentContainerStyle }) =>
        createElement(RN.ScrollView, { contentContainerStyle: contentContainerStyle as never }, children),
      View: ({ children, style }) => createElement(RN.View, { style: style as never }, children),
      Text: ({ children, variant, tone }) => {
        const fontSize = variant === "title" ? 20 : variant === "headline" ? 15 : variant === "caption" ? 12 : 14;
        const fontWeight = variant === "title" || variant === "headline" ? "600" : "400";
        const color =
          tone === "error"
            ? "#dc2626"
            : tone === "warn"
              ? "#d97706"
              : tone === "ok"
                ? "#16a34a"
                : tone === "secondary"
                  ? "#6b7280"
                  : "#111827";
        return createElement(
          RN.Text,
          { style: { fontSize, fontWeight, color, ...(variant === "mono" ? { fontFamily: "monospace" } : {}) } },
          children,
        );
      },
      Card: ({ children, testID }) =>
        createElement(
          RN.View,
          {
            testID,
            style: {
              borderRadius: 12,
              borderWidth: 1,
              borderColor: "#e5e7eb",
              padding: 12,
              backgroundColor: "#ffffff",
            },
          },
          children,
        ),
      Chip: ({ label, tone, onPress, testID }) =>
        createElement(
          RN.Pressable,
          {
            testID,
            onPress,
            style: {
              paddingHorizontal: 8,
              paddingVertical: 4,
              borderRadius: 999,
              borderWidth: 1,
              borderColor: tone === "warn" ? "#d97706" : tone === "error" ? "#dc2626" : "#d1d5db",
            },
          },
          createElement(RN.Text, { style: { fontSize: 12 } }, label),
        ),
      Button: ({ label, variant, disabled, onPress, testID }) =>
        createElement(
          RN.Pressable,
          {
            testID,
            disabled,
            onPress,
            style: {
              paddingHorizontal: 12,
              paddingVertical: 6,
              borderRadius: 8,
              borderWidth: 1,
              borderColor: variant === "danger" ? "#dc2626" : "#d1d5db",
              opacity: disabled ? 0.5 : 1,
            },
          },
          createElement(RN.Text, { style: { fontSize: 13, fontWeight: "600" } }, label),
        ),
      theme: { spacing: { xs: 4, sm: 8, md: 12, lg: 16 } },
    };
  }

  const ui = buildUiKit();

  function JobqRouteAdapter() {
    const http = mobileKernel.getService(HOST_HTTP_TOKEN);
    if (!http) return null;
    return createElement(JobqBoardScreen, { http, ui });
  }
  return { default: JobqRouteAdapter };
});

const JobqRouteView: MobilePluginRouteComponent = () => createElement(LazyJobqMobileScreen);

export const jobqManifest: ClientPluginManifest = createJobqMobileManifest();

export const jobqPlugin: ClientPlugin = {
  manifest: jobqManifest,
  setup(ctx) {
    ctx.addDisposable(ctx.registerRoute(JOBQ_BOARD_ROUTE_ID, async () => ({ default: JobqRouteView })));
  },
};

export { JOBQ_BOARD_ROUTE_ID, JOBQ_PLUGIN_ID };
