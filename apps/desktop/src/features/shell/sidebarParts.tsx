import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { PHASE_ROUTE_META } from "@/app/routes.ts";
import { Badge, Button, Icon, IconButton, ListRow, Tooltip, cn, type ListRowProps } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { SystemHealthPopover } from "./SystemHealthPopover.tsx";
import { TOP_STRIP_PX } from "./spaces.ts";
import { waitingSubtitle } from "./waiting.ts";

const GROUP_KEY_PREFIX = "opensecond:sidebar-group:";

export function readGroupOpen(id: string, fallback: boolean): boolean {
  try {
    const stored = typeof localStorage === "undefined" ? null : localStorage.getItem(GROUP_KEY_PREFIX + id);
    return stored === null ? fallback : stored === "true";
  } catch {
    return fallback;
  }
}

export function writeGroupOpen(id: string, open: boolean): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(GROUP_KEY_PREFIX + id, open ? "true" : "false");
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

interface SidebarGroupProps {
  id: string;
  title: string;
  count?: number;
  defaultOpen?: boolean;
  action?: ReactNode;
  children: ReactNode;
  "data-testid"?: string;
}

/** A quiet sidebar group: a sentence-case label that folds its rows away (its open state is remembered). */
export function SidebarGroup({ id, title, count, defaultOpen = true, action, children, "data-testid": testId }: SidebarGroupProps) {
  const [open, setOpen] = useState(() => readGroupOpen(id, defaultOpen));
  return (
    <section data-testid={testId} className="flex flex-col">
      <div className="group/label flex h-[28px] items-center justify-between gap-2 pr-1 pl-2.5">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => {
            writeGroupOpen(id, !open);
            setOpen(!open);
          }}
          className="flex min-w-0 flex-1 items-center gap-1 rounded-[var(--eh-radius-sm)] text-left text-caption font-medium text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          <span className="truncate">{title}</span>
          {count !== undefined && count > 0 && <span className="tabular-nums opacity-70">{count}</span>}
          <Icon
            name="chevron-right"
            aria-hidden="true"
            className={cn(
              "h-3 w-3 shrink-0 opacity-0 transition-[transform,opacity] duration-150 group-hover/label:opacity-100",
              open && "rotate-90",
            )}
          />
        </button>
        {action && <div className="flex shrink-0 items-center">{action}</div>}
      </div>
      {open && <div className="flex flex-col gap-px">{children}</div>}
    </section>
  );
}

/** A 32px sidebar row (rows with a second line grow to fit it). */
export function NavRow({ subtitle, className, ...rest }: ListRowProps) {
  return <ListRow subtitle={subtitle} className={cn(subtitle ? undefined : "h-[32px]", className)} {...rest} />;
}

/**
 * The trailing count beside a row: a quiet number; when it waits on you, a 6px amber dot and the number in a small
 * focal-accent pill (one of the four places the accent shows).
 */
export function Count({ value, waiting = false, testId }: { value: number; waiting?: boolean; testId?: string }) {
  if (value <= 0) return null;
  return (
    <span className="inline-flex items-center gap-1.5">
      {waiting && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />}
      <span
        data-testid={testId}
        className={cn(
          "text-caption tabular-nums",
          waiting ? "rounded-full bg-[var(--eh-selected-bg)] px-1.5 font-semibold text-[var(--eh-text)]" : "text-[var(--eh-text-faint)]",
        )}
      >
        {value}
      </span>
    </span>
  );
}

export const NAV_ICON = "h-3.5 w-3.5 text-[var(--eh-text-muted)]";

/** The Space's one focal row, its assistant's chat: lightly framed, with what it is doing on a second line. */
export function FocalRow({ className, ...rest }: ListRowProps) {
  return (
    <ListRow
      className={cn("mt-1.5 border border-[var(--eh-border)]", !rest.selected && "bg-[var(--eh-control-fill)]", className)}
      {...rest}
    />
  );
}

/** The sidebar's column below the window's top strip; the arrow keys move between its rows. */
export function SidebarBox({ stage, children }: { stage?: "new" | "active"; children: ReactNode }) {
  const navContainerRef = useRef<HTMLDivElement | null>(null);
  const handleNavKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    if ((e.target as HTMLElement)?.tagName === "INPUT") return;
    const container = navContainerRef.current;
    if (!container) return;
    const buttons = Array.from(container.querySelectorAll<HTMLElement>("button:not([disabled])"));
    if (buttons.length === 0) return;
    const idx = buttons.indexOf(document.activeElement as HTMLElement);
    e.preventDefault();
    const nextIdx = e.key === "ArrowDown" ? (idx < 0 ? 0 : (idx + 1) % buttons.length) : idx <= 0 ? buttons.length - 1 : idx - 1;
    buttons[nextIdx]?.focus();
  };

  return (
    <div
      ref={navContainerRef}
      onKeyDown={handleNavKeyDown}
      data-testid="workspace-sidebar"
      data-sidebar-stage={stage}
      className="flex h-full flex-col text-[var(--eh-text)]"
    >
      <div className="eh-drag-region shrink-0" style={{ height: TOP_STRIP_PX }} aria-hidden="true" />
      {children}
    </div>
  );
}

/** The Space's name row: lines up with the card's 46px header (and its top hairline), with the fold button on the right. */
export function SidebarHeader({ isMac, children, extra }: { isMac: boolean; children: ReactNode; extra?: ReactNode }) {
  const store = useWorkspaceStoreApi();
  return (
    <div
      className={cn(
        "eh-drag-region flex shrink-0 select-none items-center justify-between gap-1.5",
        extra ? "px-2.5 pb-2.5" : "border-b border-[var(--eh-border-subtle)] px-2",
      )}
      style={{ height: extra ? 40 : 47 }}
    >
      <div className="eh-no-drag flex min-w-0 flex-1 items-center">{children}</div>
      <div className="eh-no-drag flex shrink-0 items-center gap-1.5">
        <IconButton
          size="sm"
          variant="ghost"
          aria-label="Collapse sidebar"
          tooltip="Collapse sidebar"
          shortcut={isMac ? "⌘\\" : "Ctrl+\\"}
          onClick={() => store.getState().toggleSidebar()}
          icon={<Icon name="panel-left" className="h-4 w-4" />}
        />
        {extra}
      </div>
    </div>
  );
}

/** The quiet footer: a status line only when the connection is degraded, then Settings and a health dot. */
export function SidebarFooter({ children, bottom }: { children?: ReactNode; bottom?: ReactNode }) {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const failover = useWorkspace((s) => s.failover);
  const lastError = useWorkspace((s) => s.lastError);
  const [retryingPrimary, setRetryingPrimary] = useState(false);
  const { navigate } = store.getState();
  const isDegraded =
    connectionMode === "no_internet" ||
    connectionMode === "offline" ||
    connectionMode === "reconnecting" ||
    connectionMode === "fallback" ||
    connectionMode === "signed_out";
  const degradedLabel =
    connectionMode === "no_internet"
      ? "No internet connection"
      : connectionMode === "fallback"
        ? "Fallback"
        : connectionMode === "reconnecting"
          ? failover?.health === "slow_connecting"
            ? "Slow connection · Reconnecting…"
            : "Reconnecting…"
          : connectionMode === "signed_out"
            ? "Signed out"
            : "Offline";
  const degradedTone = connectionMode === "offline" || connectionMode === "signed_out" ? ("danger" as const) : ("warn" as const);

  return (
    <div className={cn("shrink-0 border-t border-[var(--eh-border-subtle)] pt-1.5 pb-2", bottom ? "mx-2.5 pt-2" : "px-2")}>
      {isDegraded && (
        <div className="mb-1 flex flex-col gap-1.5 rounded-[var(--eh-radius-row)] bg-[var(--eh-control-fill)] px-2.5 py-2">
          <div className="flex items-center justify-between gap-2">
            <Tooltip content={(connectionMode === "signed_out" ? lastError : failover?.lastError) ?? degradedLabel}>
              <Badge tone={degradedTone} dot>
                {degradedLabel}
              </Badge>
            </Tooltip>
            {connectionMode === "no_internet" ? (
              <button
                type="button"
                onClick={() => {
                  store
                    .getState()
                    .refreshRoomState()
                    .catch(() => undefined);
                }}
                className="text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline"
              >
                Retry
              </button>
            ) : (
              <button
                type="button"
                onClick={() => navigate({ kind: "connect" })}
                className="text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline"
              >
                {connectionMode === "signed_out" ? "Pair again" : "Switch device"}
              </button>
            )}
          </div>
          {connectionMode === "fallback" && (
            <Button
              size="sm"
              variant="secondary"
              loading={retryingPrimary}
              iconLeft={<Icon name="refresh" className="h-3 w-3" />}
              onClick={() => {
                setRetryingPrimary(true);
                store
                  .getState()
                  .tryPrimary()
                  .catch(() => undefined)
                  .finally(() => setRetryingPrimary(false));
              }}
            >
              Retry primary
            </Button>
          )}
        </div>
      )}
      {children}
      {bottom ?? (
        <div className="flex items-center gap-1">
          <NavRow
            data-testid="sidebar-nav-settings"
            title={PHASE_ROUTE_META.settings.label}
            selected={route.kind === "settings"}
            leading={<Icon name="settings" className={NAV_ICON} />}
            onClick={() => navigate({ kind: "settings" })}
            className="flex-1"
          />
          {!isDegraded && <SystemHealthPopover />}
        </div>
      )}
    </div>
  );
}

/**
 * The canvas App Sidebar's 29px row: a 16px icon, the label in list type, and a trailing count, chip or dot. When
 * something in it waits for your yes (`waiting`), it grows a short sun-coloured line under the label and a warm dot; with
 * `onReviewWaiting` that dot is its own button, straight to what waits.
 */
export function SbRow({
  label,
  leading,
  trailing,
  selected = false,
  onClick,
  className,
  waiting = 0,
  subtitle,
  onReviewWaiting,
  ...rest
}: {
  label: ReactNode;
  leading?: ReactNode;
  trailing?: ReactNode;
  selected?: boolean;
  onClick?: () => void;
  className?: string;
  /** How many things here wait for your yes. */
  waiting?: number;
  /** The short line under the label; defaults to the waiting line when something waits. */
  subtitle?: string;
  /** Opens what waits; makes the warm dot a button of its own. */
  onReviewWaiting?: () => void;
  "data-testid"?: string;
  "data-unread"?: string;
  "data-working"?: string;
  "data-visibility"?: string;
  title?: string;
}) {
  const isWaiting = waiting > 0;
  const line = subtitle ?? (isWaiting ? waitingSubtitle(waiting) : undefined);
  const testId = rest["data-testid"];
  const row = (
    <button
      type="button"
      aria-current={selected ? "page" : undefined}
      onClick={onClick}
      data-waiting={isWaiting ? "true" : undefined}
      className={cn(
        "flex w-full shrink-0 items-center gap-2.5 rounded-[var(--eh-radius-sm)] px-2.5 text-left text-list transition-colors duration-100",
        line ? "min-h-[29px] py-1" : "h-[29px]",
        "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
        selected
          ? "bg-[var(--eh-surface-raised)] font-medium text-[var(--eh-text)]"
          : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)]",
        isWaiting && onReviewWaiting && "pr-8",
        className,
      )}
      {...rest}
    >
      {leading && <span className="flex w-4 shrink-0 items-center justify-center">{leading}</span>}
      {line ? (
        <span className="flex min-w-0 flex-1 flex-col leading-[1.25]">
          <span className={cn("truncate", isWaiting && "text-[var(--eh-text)]")}>{label}</span>
          <span
            data-testid={testId ? `${testId}-subtitle` : undefined}
            className={cn("truncate text-micro", isWaiting ? "text-[var(--eh-sun-text)]" : "text-[var(--eh-text-faint)]")}
          >
            {line}
          </span>
        </span>
      ) : (
        <span className="min-w-0 flex-1 truncate">{label}</span>
      )}
      {(trailing || (isWaiting && !onReviewWaiting)) && (
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {trailing}
          {isWaiting && !onReviewWaiting && <SunDot />}
        </span>
      )}
    </button>
  );
  if (!isWaiting || !onReviewWaiting) return row;
  return (
    <div className="relative">
      {row}
      <button
        type="button"
        data-testid={testId ? `${testId}-review` : undefined}
        aria-label={`Review ${waiting} waiting for your yes`}
        title="Review what waits for your yes"
        onClick={onReviewWaiting}
        className="absolute top-1/2 right-1.5 grid h-6 w-6 -translate-y-1/2 place-items-center rounded-full transition-colors duration-100 hover:bg-[var(--eh-sun-soft)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        <SunDot />
      </button>
    </div>
  );
}

/** The warm dot: something here waits for your yes. */
export function SunDot({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-sun-dot="true"
      className={cn("h-2 w-2 shrink-0 rounded-full bg-[var(--eh-sun)] shadow-[0_0_0_3px_var(--eh-sun-soft)]", className)}
    />
  );
}

/** A quiet trailing number (Tasks 12, Connections 9). */
export function SbCount({ value, testId }: { value: number; testId?: string }) {
  if (value <= 0) return null;
  return (
    <span data-testid={testId} className="text-caption font-normal text-[var(--eh-text-faint)] tabular-nums">
      {value}
    </span>
  );
}

/** The filled count that waits on you (Needs you 3). */
export function SbBadge({ value, testId }: { value: number; testId?: string }) {
  if (value <= 0) return null;
  return (
    <span
      data-testid={testId}
      className="grid h-[18px] min-w-[18px] place-items-center rounded-full bg-[var(--eh-text)] px-[5px] text-micro font-semibold text-[var(--eh-bg)] tabular-nums"
    >
      {value}
    </span>
  );
}

/** An uppercase section label (EXTERNAL, AGENTS, CHANNELS): it folds its rows, with its + and ⋯ buttons on the right. */
export function SbSection({
  id,
  title,
  open,
  onToggle,
  actions,
  testId,
}: {
  id: string;
  title: string;
  open: boolean;
  onToggle: () => void;
  actions?: ReactNode;
  testId?: string;
}) {
  return (
    <div data-testid={testId} className="mt-3.5 mb-[5px] flex shrink-0 items-center pr-1.5 pl-2.5">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={`section-${id}`}
        onClick={onToggle}
        className="min-w-0 flex-1 truncate text-left text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase hover:text-[var(--eh-text-muted)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        {title}
      </button>
      {actions && <div className="flex shrink-0 items-center gap-0.5">{actions}</div>}
    </div>
  );
}

/** A 20px icon button beside a section label. */
export const SB_HEAD_BUTTON =
  "grid h-5 w-5 place-items-center rounded-[5px] text-[var(--eh-text-faint)] hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]";

/** A 16px square initial (or emblem) for an agent or a person. */
export function SbAvatar({ children, round = false, me = false }: { children: ReactNode; round?: boolean; me?: boolean }) {
  return (
    <span
      className={cn(
        "flex h-4 w-4 shrink-0 items-center justify-center overflow-hidden text-micro font-semibold",
        round ? "rounded-full" : "rounded-[4px]",
        me ? "bg-[var(--eh-text)] text-[var(--eh-bg)]" : "bg-[var(--eh-surface-raised)] text-[var(--eh-text)]",
      )}
    >
      {children}
    </span>
  );
}

/** The assistant's mark: the 11px OpenSecond emblem on a 16px ink square. */
export function AssistantMark() {
  return (
    <SbAvatar me>
      <svg viewBox="-54 -54 108 108" width="11" height="11" fill="currentColor" aria-hidden="true">
        <circle cx="-14" r="35" />
        <path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z" />
      </svg>
    </SbAvatar>
  );
}

/** 16px grid+plus mark for the sidebar Apps row. */
export function AppsGridPlusIcon({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 16 16"
      className={className}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      data-icon-name="apps-grid-plus"
    >
      <rect x="2" y="2" width="4.75" height="4.75" rx="1.1" />
      <rect x="9.25" y="2" width="4.75" height="4.75" rx="1.1" />
      <rect x="2" y="9.25" width="4.75" height="4.75" rx="1.1" />
      <path d="M11.625 9.25v4.75M9.25 11.625h4.75" />
    </svg>
  );
}
