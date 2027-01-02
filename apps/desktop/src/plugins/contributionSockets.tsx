import { useCallback, useMemo, useSyncExternalStore, type ReactNode } from "react";
import type {
  AvatarDecoratorBadge,
  AvatarDecoratorContribution,
  AvatarDecoratorTone,
  ClientContributionEntry,
  ComposerMentionProviderContribution,
  MessageDecoratorContribution,
  RoomHeaderExtensionContribution,
  RoomInspectorPanelContribution,
  RoomViewOverrideContribution,
} from "@opensecond/client-kernel";
import type { ChatMsg, RoomRow } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { getDesktopKernel, getDesktopKernelVersion, subscribeDesktopKernel } from "./kernelRef.ts";
import { PluginErrorBoundary } from "./PluginErrorBoundary.tsx";

export interface DesktopRoomViewOverrideContext {
  readonly roomId: number;
  readonly room?: RoomRow;
}

export interface DesktopAvatarDecoratorContext {
  readonly roomId: number;
  readonly room: RoomRow;
  readonly agentId?: string;
  readonly label: string;
  readonly surface: "sidebar" | "collapsed_rail";
}

export interface DesktopMessageDecoratorContext {
  readonly message: ChatMsg;
  readonly roomId?: number;
  readonly isPinned: boolean;
  readonly isHighlighted: boolean;
  readonly authorLabel: string;
  readonly isDirectDm: boolean;
}

export interface DesktopComposerMentionContext {
  readonly roomId: number | null;
}

export interface DesktopRoomHeaderExtensionContext {
  readonly roomId: number;
  readonly mainRoomId: number;
  readonly threadOpen: boolean;
}

export interface DesktopRoomInspectorPanelContext {
  readonly roomId: number;
  readonly agentId: string | null;
  readonly isDirectDm: boolean;
  readonly canReturnToGroup: boolean;
}

export type DesktopRoomViewOverrideEntry = ClientContributionEntry<RoomViewOverrideContribution<DesktopRoomViewOverrideContext, ReactNode>>;
export type DesktopAvatarDecoratorEntry = ClientContributionEntry<AvatarDecoratorContribution<DesktopAvatarDecoratorContext, ReactNode>>;
export type DesktopMessageDecoratorEntry = ClientContributionEntry<MessageDecoratorContribution<DesktopMessageDecoratorContext, ReactNode>>;
export type DesktopComposerMentionProviderEntry = ClientContributionEntry<
  ComposerMentionProviderContribution<DesktopComposerMentionContext, ReactNode>
>;
export type DesktopRoomHeaderExtensionEntry = ClientContributionEntry<
  RoomHeaderExtensionContribution<DesktopRoomHeaderExtensionContext, ReactNode>
>;
export type DesktopRoomInspectorPanelEntry = ClientContributionEntry<
  RoomInspectorPanelContribution<DesktopRoomInspectorPanelContext, ReactNode>
>;

const EMPTY_LIST: readonly never[] = [];
const TONE_CLASS: Record<AvatarDecoratorTone, string> = {
  danger: "bg-[var(--eh-danger)] text-[var(--eh-on-status)]",
  warn: "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)]",
  success: "bg-[var(--eh-success)] text-[var(--eh-on-status)]",
  accent: "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)]",
  neutral: "bg-[var(--eh-pressed)] text-[var(--eh-text)]",
};

const roomViewModes = new Map<string, string>();
const modeListeners = new Set<() => void>();
let modeVersion = 0;

const subscribeModes = (fn: () => void) => {
  modeListeners.add(fn);
  return () => modeListeners.delete(fn);
};
const getModeVersion = () => modeVersion;
const notifyModes = () => {
  modeVersion += 1;
  for (const fn of [...modeListeners]) fn();
};

export function setRoomViewOverrideMode(roomId: number, overrideId: string, nextMode: string): void {
  const key = `${roomId}:${overrideId}`;
  if (roomViewModes.get(key) === nextMode) return;
  roomViewModes.set(key, nextMode);
  notifyModes();
}

export function resetRoomViewOverrideModesForTests(): void {
  if (roomViewModes.size === 0) return;
  roomViewModes.clear();
  notifyModes();
}

export function useRoomViewOverrideMode(
  roomId: number,
  overrideId: string | null,
  defaultMode: string,
): readonly [string, (nextMode: string) => void] {
  const v = useSyncExternalStore(subscribeModes, getModeVersion, getModeVersion);
  const mode = useMemo(() => {
    void v;
    return overrideId ? (roomViewModes.get(`${roomId}:${overrideId}`) ?? defaultMode) : defaultMode;
  }, [defaultMode, overrideId, roomId, v]);
  const setMode = useCallback(
    (next: string) => {
      if (overrideId) setRoomViewOverrideMode(roomId, overrideId, next);
    },
    [overrideId, roomId],
  );
  return [mode, setMode] as const;
}

export function safeContributionMatch<TContext>(contribution: { matches(context: TContext): boolean }, context: TContext): boolean {
  try {
    return Boolean(contribution.matches(context));
  } catch {
    return false;
  }
}

export function safeContributionCall<T>(fn: () => T): T | null {
  try {
    const res = fn();
    return res === undefined ? null : res;
  } catch {
    return null;
  }
}

function useKernelVersion(): number {
  return useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
}

export function useRoomViewOverride(roomId: number, room?: RoomRow): DesktopRoomViewOverrideEntry | null {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveRoomViewOverrides?.<DesktopRoomViewOverrideContext, ReactNode>();
    if (!entries?.length) return null;
    const ctx: DesktopRoomViewOverrideContext = { roomId, room };
    return entries.find((e) => safeContributionMatch(e.value, ctx)) ?? null;
  }, [room, roomId, v]);
}

export function useAvatarDecorators(): readonly DesktopAvatarDecoratorEntry[] {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveAvatarDecorators?.<DesktopAvatarDecoratorContext, ReactNode>();
    return entries?.length ? entries : EMPTY_LIST;
  }, [v]);
}

export function usePluginEnabled(pluginId: string): boolean {
  const v = useKernelVersion();
  void v;
  return getDesktopKernel()?.isPluginEnabled(pluginId) ?? false;
}

export function useMessageDecorators(): readonly DesktopMessageDecoratorEntry[] {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveMessageDecorators?.<DesktopMessageDecoratorContext, ReactNode>();
    return entries?.length ? entries : EMPTY_LIST;
  }, [v]);
}

export function useComposerMentionProviders(): readonly DesktopComposerMentionProviderEntry[] {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveComposerMentionProviders?.<DesktopComposerMentionContext, ReactNode>();
    return entries?.length ? entries : EMPTY_LIST;
  }, [v]);
}

export function useRoomHeaderExtensions(): readonly DesktopRoomHeaderExtensionEntry[] {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveRoomHeaderExtensions?.<DesktopRoomHeaderExtensionContext, ReactNode>();
    return entries?.length ? entries : EMPTY_LIST;
  }, [v]);
}

export function useRoomInspectorPanels(): readonly DesktopRoomInspectorPanelEntry[] {
  const v = useKernelVersion();
  return useMemo(() => {
    void v;
    const entries = getDesktopKernel()?.resolveRoomInspectorPanels?.<DesktopRoomInspectorPanelContext, ReactNode>();
    return entries?.length ? entries : EMPTY_LIST;
  }, [v]);
}

export function avatarDecoratorToneClass(tone: AvatarDecoratorTone | undefined): string {
  return TONE_CLASS[tone ?? "neutral"];
}

export function resolveAvatarDecoratorBadge(
  decorators: readonly DesktopAvatarDecoratorEntry[],
  context: DesktopAvatarDecoratorContext,
): { entry: DesktopAvatarDecoratorEntry; badge: AvatarDecoratorBadge } | null {
  for (const entry of decorators) {
    if (!entry.value.getBadge) continue;
    const badge = safeContributionCall(() => entry.value.getBadge!(context));
    if (badge) return { entry, badge };
  }
  return null;
}

export function RoomOverrideHeaderToggle({
  entry,
  context,
  mode,
  onChangeMode,
  compact = false,
}: {
  entry: DesktopRoomViewOverrideEntry;
  context: DesktopRoomViewOverrideContext;
  mode: string;
  onChangeMode: (nextMode: string) => void;
  compact?: boolean;
}) {
  const { value, pluginId } = entry;
  if (value.renderHeaderToggle) {
    const custom = safeContributionCall(() => value.renderHeaderToggle!(context, mode, onChangeMode));
    if (custom === null || custom === false) return null;
    return (
      <PluginErrorBoundary pluginId={pluginId} pluginName={pluginId} slotId={`room-override-toggle:${value.id}`} inline>
        {custom}
      </PluginErrorBoundary>
    );
  }
  if (!value.modes || value.modes.length <= 1) return null;
  return (
    <div
      role="tablist"
      aria-label="Room view mode"
      data-testid={`room-override-toggle-${value.id}`}
      className={cn(
        "flex rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-0.5",
        compact ? "h-8" : "h-9",
      )}
    >
      {value.modes.map((opt) => (
        <button
          key={opt.id}
          type="button"
          role="tab"
          aria-selected={mode === opt.id}
          data-testid={`room-override-mode-${opt.id}`}
          onClick={() => onChangeMode(opt.id)}
          className={cn(
            "flex items-center gap-1.5 rounded-full px-3 text-tab transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            mode === opt.id
              ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border)]"
              : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
          )}
        >
          {opt.label}
        </button>
      ))}
    </div>
  );
}

export function DecoratedAvatarHost({
  decorators,
  context,
  popoverOpen,
  onTogglePopover,
  onFallbackClick,
  testIdPrefix,
  children,
}: {
  decorators: readonly DesktopAvatarDecoratorEntry[];
  context: DesktopAvatarDecoratorContext | null;
  popoverOpen: boolean;
  onTogglePopover: () => void;
  onFallbackClick: () => void;
  testIdPrefix: string;
  children: ReactNode;
}) {
  if (!context || decorators.length === 0) return <>{children}</>;
  const matched = decorators.filter((e) => safeContributionMatch(e.value, context));
  if (matched.length === 0) return <>{children}</>;

  const ringEntry = matched.find((e) => typeof e.value.renderRing === "function");
  const ringNode = ringEntry ? safeContributionCall(() => ringEntry.value.renderRing!(context)) : null;
  const badgeRes = resolveAvatarDecoratorBadge(matched, context);
  const popEntry = matched.find((e) => typeof e.value.renderPopover === "function");
  const popNode = popoverOpen && popEntry ? safeContributionCall(() => popEntry.value.renderPopover!(context)) : null;
  const hasRing = ringNode !== null && ringNode !== false;
  if (!hasRing && !badgeRes && (popNode === null || popNode === false)) return <>{children}</>;

  return (
    <>
      <span className="relative inline-flex shrink-0 items-center justify-center">
        {children}
        {hasRing && ringEntry && (
          <span
            data-avatar-decorator="true"
            data-testid={`${testIdPrefix}avatar-decorator-ring-${context.roomId}`}
            onClick={
              popEntry
                ? (e) => {
                    e.stopPropagation();
                    onTogglePopover();
                  }
                : undefined
            }
            className="relative z-[2] inline-flex items-center"
          >
            <PluginErrorBoundary
              pluginId={ringEntry.pluginId}
              pluginName={ringEntry.pluginId}
              slotId={`avatar-ring:${ringEntry.id}`}
              inline
            >
              {ringNode}
            </PluginErrorBoundary>
          </span>
        )}
        {badgeRes && (
          <button
            type="button"
            data-avatar-decorator="true"
            data-testid={`${testIdPrefix}avatar-decorator-badge-${context.roomId}`}
            aria-label={badgeRes.badge.label ?? `${context.label} status`}
            aria-expanded={popEntry ? popoverOpen : undefined}
            onClick={(e) => {
              e.stopPropagation();
              if (popEntry) onTogglePopover();
              else onFallbackClick();
            }}
            className={cn(
              "absolute -top-1 -right-1 z-[2] inline-flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-micro font-semibold tabular-nums ring-2 ring-[var(--eh-bg)]",
              avatarDecoratorToneClass(badgeRes.badge.tone),
            )}
          >
            {badgeRes.badge.count ?? badgeRes.badge.label ?? ""}
          </button>
        )}
      </span>
      {popNode !== null && popNode !== false && popEntry && (
        <div
          data-avatar-decorator="true"
          data-testid={`${testIdPrefix}avatar-decorator-popover-${context.roomId}`}
          className="absolute top-full left-0 z-30 mt-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-2 shadow-[var(--eh-shadow-lg)]"
        >
          <PluginErrorBoundary pluginId={popEntry.pluginId} pluginName={popEntry.pluginId} slotId={`avatar-popover:${popEntry.id}`}>
            {popNode}
          </PluginErrorBoundary>
        </div>
      )}
    </>
  );
}
