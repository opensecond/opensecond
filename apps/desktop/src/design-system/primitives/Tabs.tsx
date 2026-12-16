import { createContext, useContext, useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";

interface TabsContextValue {
  baseId: string;
  value: string;
  onChange: (value: string) => void;
  variant: "underline" | "pill";
}

const TabsContext = createContext<TabsContextValue | null>(null);

export interface TabsProps {
  value: string;
  onValueChange: (value: string) => void;
  variant?: "underline" | "pill";
  children: ReactNode;
  className?: string;
}

/** Accessible tab container supporting underline and pill treatments. */
export function Tabs({ value, onValueChange, variant = "underline", children, className }: TabsProps) {
  const baseId = useId();
  return (
    <TabsContext.Provider value={{ baseId, value, onChange: onValueChange, variant }}>
      <div className={cn("flex flex-col gap-3", className)}>{children}</div>
    </TabsContext.Provider>
  );
}

export interface TabListProps {
  "aria-label"?: string;
  children: ReactNode;
  className?: string;
}

export function TabList({ "aria-label": ariaLabel, children, className }: TabListProps) {
  const ctx = useContext(TabsContext);
  const listRef = useRef<HTMLDivElement | null>(null);
  if (!ctx) throw new Error("TabList must be used within Tabs");

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const buttons = Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]:not([disabled])') ?? []);
    if (buttons.length === 0) return;
    const idx = buttons.findIndex((btn) => btn === document.activeElement);
    if (idx < 0) return;

    let next: HTMLButtonElement | undefined;
    if (e.key === "ArrowRight") next = buttons[(idx + 1) % buttons.length];
    else if (e.key === "ArrowLeft") next = buttons[(idx - 1 + buttons.length) % buttons.length];
    else if (e.key === "Home") next = buttons[0];
    else if (e.key === "End") next = buttons[buttons.length - 1];

    if (!next) return;
    e.preventDefault();
    next.focus();
    next.click();
  };

  return (
    <div
      ref={listRef}
      role="tablist"
      aria-label={ariaLabel}
      onKeyDown={handleKeyDown}
      className={cn(
        ctx.variant === "underline"
          ? "flex items-center gap-1 border-b border-[var(--eh-border-subtle)]"
          : "inline-flex items-center gap-0.5 rounded-full bg-[var(--eh-control-fill)] p-0.5",
        className,
      )}
    >
      {children}
    </div>
  );
}

export interface TabProps {
  value: string;
  children: ReactNode;
  disabled?: boolean;
  badge?: ReactNode;
  className?: string;
}

export function Tab({ value, children, disabled = false, badge, className }: TabProps) {
  const ctx = useContext(TabsContext);
  if (!ctx) throw new Error("Tab must be used within Tabs");
  const selected = ctx.value === value;
  const tabId = `${ctx.baseId}-tab-${value}`;
  const panelId = `${ctx.baseId}-panel-${value}`;

  return (
    <button
      id={tabId}
      type="button"
      role="tab"
      aria-selected={selected}
      aria-controls={panelId}
      tabIndex={selected ? 0 : -1}
      disabled={disabled}
      onClick={() => ctx.onChange(value)}
      className={cn(
        "relative inline-flex items-center gap-1.5 text-list font-medium transition-colors",
        "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
        "disabled:pointer-events-none disabled:opacity-45",
        ctx.variant === "underline"
          ? cn(
              "px-3 py-2",
              selected
                ? "text-[var(--eh-text)] after:absolute after:inset-x-2 after:-bottom-px after:h-[2px] after:rounded-full after:bg-[var(--eh-text)]"
                : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
            )
          : cn(
              "h-8 rounded-full px-3.5",
              selected
                ? "border border-[var(--eh-control-edge)] bg-[var(--eh-control-active)] text-[var(--eh-text)]"
                : "border border-transparent text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
            ),
        className,
      )}
    >
      <span>{children}</span>
      {badge}
    </button>
  );
}

export interface TabPanelProps {
  value: string;
  children: ReactNode;
  className?: string;
}

export function TabPanel({ value, children, className }: TabPanelProps) {
  const ctx = useContext(TabsContext);
  if (!ctx) throw new Error("TabPanel must be used within Tabs");
  if (ctx.value !== value) return null;

  return (
    <div id={`${ctx.baseId}-panel-${value}`} role="tabpanel" aria-labelledby={`${ctx.baseId}-tab-${value}`} className={className}>
      {children}
    </div>
  );
}
