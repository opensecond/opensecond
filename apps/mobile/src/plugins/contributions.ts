import type {
  AvatarDecoratorBadge,
  AvatarDecoratorContribution,
  ClientContributionEntry,
  ClientKernel,
  MessageDecoratorContribution,
  RoomViewOverrideContribution,
} from "@opensecond/client-kernel";
import { createElement, isValidElement, useMemo, useSyncExternalStore, type ReactNode } from "react";
import type { ChatMsg, MessageBlock, RoomRow } from "@/api";
import type { HomeRow } from "@/features/team/model";
import type { RootScreenProps } from "@/navigation/types";
import { mobileKernel } from "./kernel";
import { PluginErrorBoundary } from "./PluginErrorBoundary";

/** Context passed to Mobile `roomViewOverrides` contributions mounted in `ChatScreen`. */
export interface MobileRoomViewOverrideContext {
  readonly roomId: number;
  readonly room: RoomRow | undefined;
  readonly spaceId: number | null;
  readonly topInset: number;
  readonly bottomInset: number;
  readonly isThread: boolean;
  readonly isNewThread: boolean;
  readonly emberLiteActive: boolean;
  readonly navigation: RootScreenProps<"Chat">["navigation"];
  readonly routeParams: RootScreenProps<"Chat">["route"]["params"];
}

/** Context passed to Mobile `avatarDecorators` contributions mounted in `HomeScreen` / `HomeRowView`. */
export interface MobileAvatarDecoratorContext {
  readonly row: HomeRow;
  readonly roomId: number;
  readonly agentId?: string | null;
  readonly kind: HomeRow["kind"];
  readonly isOpen?: boolean;
  readonly onClose?: () => void;
  readonly onPress?: () => void;
}

/** Context passed to Mobile `messageDecorators` contributions mounted in `MessageList` / `Bubbles`. */
export interface MobileMessageDecoratorContext {
  readonly roomId?: number;
  readonly messageId?: number;
  readonly message?: ChatMsg;
  readonly text: string;
  readonly mine: boolean;
  readonly event?: boolean;
  readonly at?: string | null;
  readonly blocks?: readonly MessageBlock[] | null;
  readonly onLink?: (url: string) => void;
  readonly onOpenThread?: (room: number) => void;
}

export type MobileRoomViewOverrideEntry = ClientContributionEntry<RoomViewOverrideContribution<MobileRoomViewOverrideContext, ReactNode>>;
export type MobileAvatarDecoratorEntry = ClientContributionEntry<AvatarDecoratorContribution<MobileAvatarDecoratorContext, ReactNode>>;
export type MobileMessageDecoratorEntry = ClientContributionEntry<MessageDecoratorContribution<MobileMessageDecoratorContext, ReactNode>>;

/** Active popover/sheet opened from an `avatarDecorators` contribution on a Home row. */
export interface ActiveAvatarDecoratorPopover {
  readonly entry: MobileAvatarDecoratorEntry;
  readonly context: MobileAvatarDecoratorContext;
}

const EMPTY_ROOM_OVERRIDES: readonly MobileRoomViewOverrideEntry[] = [];
const EMPTY_AVATAR_DECORATORS: readonly MobileAvatarDecoratorEntry[] = [];
const EMPTY_MESSAGE_DECORATORS: readonly MobileMessageDecoratorEntry[] = [];

function useKernelVersion(kernel: ClientKernel): number {
  return useSyncExternalStore(kernel.subscribe, kernel.getVersion, kernel.getVersion);
}

/** Reactively subscribes to whether `pluginId` is currently registered and enabled on `kernel` (defaults to `mobileKernel`). */
export function usePluginEnabled(pluginId: string, kernel: ClientKernel = mobileKernel): boolean {
  const version = useKernelVersion(kernel);
  return version >= 0 && kernel.isPluginEnabled(pluginId);
}

/** Subscribes to `roomViewOverrides` registered on `kernel` (defaults to `mobileKernel`). */
export function useRoomViewOverrides(kernel: ClientKernel = mobileKernel): readonly MobileRoomViewOverrideEntry[] {
  const version = useKernelVersion(kernel);
  return useMemo(() => {
    if (version < 0 || typeof kernel.resolveRoomViewOverrides !== "function") return EMPTY_ROOM_OVERRIDES;
    const resolved = kernel.resolveRoomViewOverrides<MobileRoomViewOverrideContext, ReactNode>();
    return resolved.length > 0 ? resolved : EMPTY_ROOM_OVERRIDES;
  }, [kernel, version]);
}

/** Subscribes to `avatarDecorators` registered on `kernel` (defaults to `mobileKernel`). */
export function useAvatarDecorators(kernel: ClientKernel = mobileKernel): readonly MobileAvatarDecoratorEntry[] {
  const version = useKernelVersion(kernel);
  return useMemo(() => {
    if (version < 0 || typeof kernel.resolveAvatarDecorators !== "function") return EMPTY_AVATAR_DECORATORS;
    const resolved = kernel.resolveAvatarDecorators<MobileAvatarDecoratorContext, ReactNode>();
    return resolved.length > 0 ? resolved : EMPTY_AVATAR_DECORATORS;
  }, [kernel, version]);
}

/** Subscribes to `messageDecorators` registered on `kernel` (defaults to `mobileKernel`). */
export function useMessageDecorators(kernel: ClientKernel = mobileKernel): readonly MobileMessageDecoratorEntry[] {
  const version = useKernelVersion(kernel);
  return useMemo(() => {
    if (version < 0 || typeof kernel.resolveMessageDecorators !== "function") return EMPTY_MESSAGE_DECORATORS;
    const resolved = kernel.resolveMessageDecorators<MobileMessageDecoratorContext, ReactNode>();
    return resolved.length > 0 ? resolved : EMPTY_MESSAGE_DECORATORS;
  }, [kernel, version]);
}

/** Runtime guard ensuring a plugin contribution returned a valid ReactNode before mounting. */
export function isRenderableNode(value: unknown): value is ReactNode {
  if (value === null || value === undefined || typeof value === "boolean" || typeof value === "string" || typeof value === "number") {
    return true;
  }
  if (isValidElement(value)) return true;
  return Array.isArray(value) && value.every(isRenderableNode);
}

/** Returns the first matching `roomViewOverrides` contribution in priority order, isolating matcher errors. */
export function matchRoomViewOverride(
  entries: readonly MobileRoomViewOverrideEntry[],
  context: MobileRoomViewOverrideContext,
): MobileRoomViewOverrideEntry | null {
  for (const entry of entries) {
    try {
      if (entry.value.matches(context)) {
        return entry;
      }
    } catch {
      // Fault-isolate malformed extension matchers.
    }
  }
  return null;
}

/** Returns all matching `avatarDecorators` contributions in priority order, isolating matcher errors. */
export function matchAvatarDecorators(
  entries: readonly MobileAvatarDecoratorEntry[],
  context: MobileAvatarDecoratorContext,
): readonly MobileAvatarDecoratorEntry[] {
  if (entries.length === 0) return EMPTY_AVATAR_DECORATORS;
  const matched: MobileAvatarDecoratorEntry[] = [];
  for (const entry of entries) {
    try {
      if (entry.value.matches(context)) {
        matched.push(entry);
      }
    } catch {
      // Fault-isolate malformed extension matchers.
    }
  }
  return matched;
}

/** Returns the first non-null badge emitted by matching `avatarDecorators`, isolating badge errors. */
export function resolveAvatarDecoratorBadge(
  matched: readonly MobileAvatarDecoratorEntry[],
  context: MobileAvatarDecoratorContext,
): { readonly entry: MobileAvatarDecoratorEntry; readonly badge: AvatarDecoratorBadge } | null {
  for (const entry of matched) {
    if (!entry.value.getBadge) continue;
    try {
      const badge = entry.value.getBadge(context);
      if (badge) return { entry, badge };
    } catch {
      // Fault-isolate malformed extension badge getters.
    }
  }
  return null;
}

/** Returns all matching `messageDecorators` contributions in priority order, isolating matcher errors. */
export function matchMessageDecorators(
  entries: readonly MobileMessageDecoratorEntry[],
  context: MobileMessageDecoratorContext,
): readonly MobileMessageDecoratorEntry[] {
  if (entries.length === 0) return EMPTY_MESSAGE_DECORATORS;
  const matched: MobileMessageDecoratorEntry[] = [];
  for (const entry of entries) {
    try {
      if (entry.value.matches(context)) {
        matched.push(entry);
      }
    } catch {
      // Fault-isolate malformed extension matchers.
    }
  }
  return matched;
}

/** Safely invokes a plugin contribution renderer and wraps non-empty results in `PluginErrorBoundary`. */
export function renderIsolatedContribution(pluginId: string, slotId: string, render: () => ReactNode, inline = false): ReactNode {
  try {
    const rendered = render();
    if (rendered === null || rendered === undefined || rendered === false || !isRenderableNode(rendered)) {
      return null;
    }
    return createElement(
      PluginErrorBoundary,
      {
        key: `${pluginId}:${slotId}`,
        pluginId,
        pluginName: pluginId,
        slotId,
        inline,
      },
      rendered,
    );
  } catch {
    return null;
  }
}
