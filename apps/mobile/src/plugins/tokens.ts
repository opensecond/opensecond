import {
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  createServiceToken,
  type ClientKernel,
  type ClientPluginManifest,
  type ClientUiSlotDecl,
  type MessageBlockRegistry,
} from "@opensecond/client-kernel";
import type { ClientRouteDecl, HostHttpClient, HostNavigation, HostStorage, HostUiBridge } from "@opensecond/client-kernel/host";
import type { ComponentType } from "react";
import type { StoreApi } from "zustand/vanilla";
import type { OpenSecondApi } from "@/api";
import type { OpenSecondHttp } from "@/api/http";
import type { HealthState } from "@/health/sharing";
import type { PushState } from "@/push/registration";
import type { createLiveActivitySync } from "@/services/liveActivity";
import type { ConnectionState } from "@/state/connection";
import type { PrefsState } from "@/state/prefs";
import type { SessionState } from "@/state/session";
import type { ThemeState } from "@/state/theme";
import type { SyncEngine } from "@/sync";

/** Handle exposed by the iOS Live Activities sync coordinator. */
export type MobileLiveActivitiesService = ReturnType<typeof createLiveActivitySync>;

/** Typed map of core services bound onto the mobile client microkernel. */
export interface MobileServices {
  readonly api: OpenSecondApi;
  readonly http?: OpenSecondHttp;
  readonly hostHttp?: HostHttpClient;
  readonly hostStorage?: HostStorage;
  readonly hostNavigation?: HostNavigation;
  readonly hostUi?: HostUiBridge;
  readonly messageBlocks?: MessageBlockRegistry;
  readonly syncEngine: SyncEngine;
  readonly session: StoreApi<SessionState>;
  readonly connection: StoreApi<ConnectionState>;
  readonly prefs: StoreApi<PrefsState>;
  readonly theme: StoreApi<ThemeState>;
  readonly push: StoreApi<PushState>;
  readonly health: StoreApi<HealthState>;
  readonly liveActivities: MobileLiveActivitiesService;
}

export { HOST_HTTP_TOKEN, HOST_MESSAGE_BLOCKS_TOKEN, HOST_NAVIGATION_TOKEN, HOST_STORAGE_TOKEN, HOST_UI_TOKEN };

export const MOBILE_API_TOKEN = createServiceToken<OpenSecondApi>("mobile.api");
export const MOBILE_SYNC_ENGINE_TOKEN = createServiceToken<SyncEngine>("mobile.syncEngine");
export const MOBILE_SESSION_TOKEN = createServiceToken<StoreApi<SessionState>>("mobile.session");
export const MOBILE_CONNECTION_TOKEN = createServiceToken<StoreApi<ConnectionState>>("mobile.connection");
export const MOBILE_PREFS_TOKEN = createServiceToken<StoreApi<PrefsState>>("mobile.prefs");
export const MOBILE_THEME_TOKEN = createServiceToken<StoreApi<ThemeState>>("mobile.theme");
export const MOBILE_PUSH_TOKEN = createServiceToken<StoreApi<PushState>>("mobile.push");
export const MOBILE_HEALTH_TOKEN = createServiceToken<StoreApi<HealthState>>("mobile.health");
export const MOBILE_LIVE_ACTIVITIES_TOKEN = createServiceToken<MobileLiveActivitiesService>("mobile.liveActivities");

/** Props passed to every lazily mounted mobile plugin UI slot component. */
export interface MobilePluginSlotComponentProps {
  readonly pluginId: string;
  readonly manifest: ClientPluginManifest;
  readonly declaration: ClientUiSlotDecl;
  readonly kernel: ClientKernel;
  readonly context?: Readonly<Record<string, unknown>>;
}

/** Component signature accepted by mobile UI slots registered on the client kernel. */
export type MobilePluginSlotComponent = ComponentType<MobilePluginSlotComponentProps>;

/** Props passed to every lazily mounted mobile plugin route component. */
export interface MobilePluginRouteComponentProps {
  readonly pluginId: string;
  readonly manifest: ClientPluginManifest;
  readonly declaration: ClientRouteDecl;
  readonly kernel: ClientKernel;
  readonly params?: Readonly<Record<string, unknown>>;
  readonly navigation?: unknown;
  readonly route?: unknown;
}

/** Component signature accepted by mobile dynamic routes registered on the client kernel. */
export type MobilePluginRouteComponent = ComponentType<MobilePluginRouteComponentProps>;
