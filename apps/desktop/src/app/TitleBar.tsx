import { IconButton, LivingEmberMark, useTheme, Icon } from "@/design-system/index.ts";
import { cn } from "@/design-system/utils/cn.ts";
import type { PlatformInfo } from "@/shared/ipc.ts";

export type AppRoute = "workspace" | "connect" | "gallery";

export interface TitleBarProps {
  route: AppRoute;
  onRouteChange: (route: AppRoute) => void;
  /** Whether there is a workspace to return to; onboarding has none, so it shows no back arrow. */
  canGoBack?: boolean;
  onThemeChange?: (appearance: "light" | "dark") => void;
  platform: PlatformInfo;
  onMinimize: () => void;
  onToggleMaximize: () => void;
  onClose: () => void;
}

/** Borderless 46px native drag title bar used only for standalone pre-workspace routes (connect / dev gallery). */
export function TitleBar({
  route,
  onRouteChange,
  canGoBack = true,
  onThemeChange,
  platform,
  onMinimize,
  onToggleMaximize,
  onClose,
}: TitleBarProps) {
  const { scheme, setAppearance } = useTheme();
  const isMac = platform.platform === "darwin";
  const isWin = platform.isElectron && platform.platform === "win32";
  const isLinuxElectron = platform.isElectron && platform.platform === "linux";

  return (
    <header
      className={cn(
        "eh-drag-region flex h-[46px] shrink-0 select-none items-center justify-between gap-3 bg-[var(--eh-bg)] px-4",
        isWin && "pr-[140px]",
      )}
    >
      <div className="eh-no-drag flex items-center gap-2">
        {isMac && <div className="w-[72px] shrink-0" aria-hidden="true" />}
        {canGoBack && (
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Return to workspace"
            tooltip="Return to workspace"
            onClick={() => onRouteChange("workspace")}
            icon={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
          />
        )}
        <div className="flex items-center gap-2">
          <LivingEmberMark size={16} state="idle" />
          <span className="text-list font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
            {route === "connect" ? "Connect" : "OpenSecond"}
          </span>
        </div>
      </div>

      <div className="eh-no-drag flex items-center gap-1">
        <IconButton
          size="sm"
          variant="ghost"
          aria-label={scheme === "dark" ? "Switch to light appearance" : "Switch to dark appearance"}
          tooltip={scheme === "dark" ? "Light appearance" : "Dark appearance"}
          onClick={() => {
            const next = scheme === "dark" ? "light" : "dark";
            setAppearance(next);
            onThemeChange?.(next);
          }}
          icon={scheme === "dark" ? <Icon name="sun" className="h-3.5 w-3.5" /> : <Icon name="moon" className="h-3.5 w-3.5" />}
        />

        {isLinuxElectron && (
          <div className="ml-1 flex items-center gap-0.5 pl-1.5">
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Minimize window"
              onClick={onMinimize}
              icon={<Icon name="minus" className="h-3.5 w-3.5" />}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label={platform.isMaximized ? "Restore window" : "Maximize window"}
              onClick={onToggleMaximize}
              icon={<Icon name="square" className="h-3 w-3" />}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Close window"
              onClick={onClose}
              icon={<Icon name="x" className="h-3.5 w-3.5" />}
            />
          </div>
        )}
      </div>
    </header>
  );
}
