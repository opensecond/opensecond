import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { PROACTIVE_PAGE_ROUTE_ID, PROACTIVE_PLUGIN_ID, createProactiveMobileManifest } from "@opensecond/ext-proactive/manifest";
import { createProactiveMobilePlugin } from "@opensecond/ext-proactive/mobile";

export { PROACTIVE_PAGE_ROUTE_ID, PROACTIVE_PLUGIN_ID };

/**
 * Canonical Mobile manifest for `@opensecond/ext-proactive`.
 * Defaults to `serverManaged: true` and `defaultEnabled: false` so Minimal Core stays clean
 * until the user enables the Proactive extension.
 */
export const proactiveManifest: ClientPluginManifest = createProactiveMobileManifest({
  platforms: ["mobile"],
  serverManaged: true,
  defaultEnabled: false,
});

/** Thin Mobile host adapter backed by `@opensecond/ext-proactive/mobile`. */
export const proactivePlugin: ClientPlugin = createProactiveMobilePlugin({
  manifest: proactiveManifest,
});
