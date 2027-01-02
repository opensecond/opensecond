// License: PolyForm-Noncommercial-1.0.0

import { useEffect, useSyncExternalStore, type ComponentType, type ReactNode } from "react";
import type { AgentRow, RoomRow } from "@opensecond/api-types";
import type { DesktopRoute } from "@/app/routes.ts";
import type { TeammateRole } from "@/design-system/theme/castPalette.ts";
import type { MentionChipRole, MentionPresence } from "@/design-system/theme/mentionTokens.ts";
import { getDesktopKernel, getDesktopKernelVersion, notifyDesktopKernelChange, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical identifier for the Agents Desktop plugin (`"agents"`). */
export const AGENTS_PLUGIN_ID = "agents" as const;

/** Canonical route identifier for the Desktop Teammates page (`"agents.teammates"`). */
export const TEAMMATES_PAGE_ROUTE_ID = "agents.teammates" as const;

/** Canonical extension route identifiers registered by the Agents Desktop plugin. */
export const AGENTS_ROUTE_IDS = {
  teammates: TEAMMATES_PAGE_ROUTE_ID,
} as const;

export type AgentsRouteId = (typeof AGENTS_ROUTE_IDS)[keyof typeof AGENTS_ROUTE_IDS];

const AGENTS_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(AGENTS_ROUTE_IDS));

/** Minimal thinking phase contract shared between Core thinking rows and the lazy Hair Bot renderer. */
export type ThinkingPhase = "thinking" | "typing" | "done";

export interface AgentsCastTileProps {
  readonly role: TeammateRole;
  readonly state?: "idle" | "working" | "waiting" | "happy" | "resting";
  readonly size?: number;
  readonly radius?: number;
  readonly name?: string;
  readonly decorative?: boolean;
  readonly className?: string;
  readonly "data-testid"?: string;
}

export interface AgentsCastGroupTileProps {
  readonly roles: readonly TeammateRole[];
  readonly size?: number;
  readonly radius?: number;
  readonly className?: string;
}

export interface AgentsTeammateAvatarProps {
  readonly role?: TeammateRole;
  readonly state?: "idle" | "working" | "waiting" | "happy" | "resting";
  readonly size?: number;
  readonly name?: string;
  readonly decorative?: boolean;
  readonly className?: string;
  readonly "data-testid"?: string;
}

export interface AgentsBotIconMarkProps {
  readonly role?: TeammateRole;
  readonly size?: number;
  readonly className?: string;
}

export interface AgentsLivingHairBotProps {
  readonly role: TeammateRole;
  readonly name?: string;
  readonly size?: number;
  readonly orbSize?: number;
  readonly index?: number;
  readonly phase?: ThinkingPhase;
  readonly showAura?: boolean;
  readonly still?: boolean;
  readonly reducedMotion?: boolean;
  readonly "data-testid"?: string;
}

export interface AgentsMentionAvatarProps {
  readonly role: MentionChipRole;
  readonly name: string;
  readonly size?: number;
  readonly presence?: MentionPresence;
}

export interface AgentsChatContextSnapshot {
  readonly kind: "create" | "adjust";
  readonly spaceId?: number;
  readonly spaceName: string;
  readonly agentId?: string;
  readonly agentName?: string;
}

export interface AgentsStarterTeammate {
  readonly id: string;
  readonly name: string;
  readonly role: TeammateRole;
  readonly job: string;
  readonly moment: { readonly title: string; readonly when: string };
}

/**
 * Rich UI components and helpers registered by `@opensecond/ext-agents/desktop` ONLY when the
 * `agents` plugin is enabled and activated. When `agents` is disabled (default on fresh Minimal
 * Core installs), `getAgentsRuntime()` is `null` and Core renders clean lightweight fallbacks.
 */
export interface AgentsDesktopRuntime {
  readonly CastTile: ComponentType<AgentsCastTileProps>;
  readonly CastGroupTile: ComponentType<AgentsCastGroupTileProps>;
  readonly TeammateAvatar: ComponentType<AgentsTeammateAvatarProps>;
  readonly BotIconMark: ComponentType<AgentsBotIconMarkProps>;
  readonly LivingHairBot: ComponentType<AgentsLivingHairBotProps>;
  readonly MentionAvatar: ComponentType<AgentsMentionAvatarProps>;
  readonly MultiAgentDock: ComponentType<{ readonly roomName: string }>;
  readonly ImportTeammateDialog: ComponentType<{ readonly initialCode?: string; readonly onClose: () => void }>;
  readonly HatchBotDialog: ComponentType<{
    readonly open: boolean;
    readonly onOpenChange: (open: boolean) => void;
    readonly roomId: number | null;
    readonly onNavigate: (route: DesktopRoute) => void;
  }>;
  readonly AddTeammateAsk: ComponentType<{
    readonly name: string;
    readonly role: TeammateRole;
    readonly channelLabel: string | null;
    readonly onOnce: () => void;
    readonly onAdd: () => void;
  }>;
  readonly TeammateWorkspace: ComponentType<{
    readonly compact?: boolean;
    readonly initialAgentId?: string;
    readonly initialSpaceId?: number | null;
    readonly showSpacePills?: boolean;
    readonly onCloseContainer?: () => void;
  }>;
  readonly W6TeammatesPrivacy: ComponentType<{
    readonly demo: boolean;
    readonly initialAgentId?: string;
    readonly opened?: string;
  }>;
  readonly renderHostShell: (children: ReactNode) => ReactNode;
  readonly getTeammateChatContext: (roomId: number) => AgentsChatContextSnapshot | null;
  readonly clearTeammateChatContext: (roomId: number) => void;
  readonly subscribeTeammateChatContext: (listener: () => void) => () => void;
  readonly openOrCreateAgentDm: (agent: Pick<AgentRow, "id" | "name" | "dmRoomId" | "room">) => Promise<number | null>;
  readonly openChiefWithNewTeammateDraft: (spaceName: string) => void;
  readonly humanRoleSummary: (agent: AgentRow, spaceName?: string) => string;
  readonly resolveAgentSpaceId: (agent: AgentRow, rooms: readonly RoomRow[]) => number;
  readonly starterTeammates: readonly AgentsStarterTeammate[];
  readonly defaultStarterPicks: readonly string[];
  readonly importStarterTeammates: (picks: readonly string[]) => Promise<{ failed: readonly { id: string }[] }>;
}

let activeRuntime: AgentsDesktopRuntime | null = null;
const runtimeListeners = new Set<() => void>();

function notifyRuntimeListeners(): void {
  for (const listener of [...runtimeListeners]) {
    listener();
  }
}

/** Registers the active lazy-loaded Agents desktop runtime; returns a disposer clearing it on unload/disable. */
export function registerAgentsRuntime(runtime: AgentsDesktopRuntime): () => void {
  activeRuntime = runtime;
  notifyRuntimeListeners();
  return () => {
    if (activeRuntime === runtime) {
      activeRuntime = null;
      notifyRuntimeListeners();
    }
  };
}

/** Returns the active Agents desktop runtime when the plugin is enabled & activated, else `null`. */
export function getAgentsRuntime(): AgentsDesktopRuntime | null {
  return isAgentsPluginEnabled() ? activeRuntime : null;
}

const subscribeRuntime = (listener: () => void): (() => void) => {
  runtimeListeners.add(listener);
  const unsubKernel = subscribeDesktopKernel(listener);
  return () => {
    runtimeListeners.delete(listener);
    unsubKernel();
  };
};

/** Returns `true` when the Agents plugin is registered and currently enabled on the active Desktop kernel. */
export function isAgentsPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(AGENTS_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Agents plugin. */
export function isAgentsExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && AGENTS_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to the Teammates extension route only when the Agents plugin is enabled; returns whether navigation occurred. */
export function navigateToAgentsRoute(navigate: (route: DesktopRoute) => void, params?: Record<string, string>): boolean {
  if (!isAgentsPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId: TEAMMATES_PAGE_ROUTE_ID,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}

/** Triggers lazy activation of the Agents plugin when enabled and not yet activated. */
export function activateAgentsPlugin(): Promise<boolean> {
  const kernel = getDesktopKernel();
  if (!kernel || !kernel.isPluginEnabled(AGENTS_PLUGIN_ID)) return Promise.resolve(false);
  if (kernel.isPluginActivated(AGENTS_PLUGIN_ID) && activeRuntime) return Promise.resolve(true);
  return kernel
    .activatePlugin(AGENTS_PLUGIN_ID)
    .then((ok) => {
      if (ok) notifyDesktopKernelChange();
      return ok;
    })
    .catch(() => false);
}

/** Reactive hook returning whether the Agents plugin is currently enabled on the Desktop kernel. */
export function useAgentsPluginEnabled(): boolean {
  const version = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  void version;
  return isAgentsPluginEnabled();
}

/**
 * Reactive hook returning the lazy-loaded `AgentsDesktopRuntime` when `agents` is enabled.
 * Automatically triggers lazy chunk activation ONLY when `agents` is enabled (never on Minimal Core installs).
 */
export function useAgentsRuntime(): AgentsDesktopRuntime | null {
  const enabled = useAgentsPluginEnabled();
  const runtime = useSyncExternalStore(subscribeRuntime, getAgentsRuntime, getAgentsRuntime);
  useEffect(() => {
    if (enabled && !runtime) {
      activateAgentsPlugin().catch(() => undefined);
    }
  }, [enabled, runtime]);
  return enabled ? runtime : null;
}
