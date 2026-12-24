import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { MENU_ITEM, OVERLAY_SURFACE } from "./fieldLook.ts";

export type MenuEntry =
  | {
      kind?: "item";
      id: string;
      label: string;
      subtitle?: string;
      icon?: ReactNode;
      shortcut?: string;
      danger?: boolean;
      disabled?: boolean;
      onSelect: () => void;
    }
  | { kind: "separator"; id: string }
  | { kind: "label"; id: string; label: string };

export interface MenuListProps {
  items: readonly MenuEntry[];
  onClose: (reason?: "escape" | "select") => void;
  className?: string;
  "aria-label"?: string;
}

/** Shared keyboard-navigable menu list used by both `DropdownMenu` and `ContextMenu`. */
export function MenuList({ items, onClose, className, "aria-label": ariaLabel }: MenuListProps) {
  const actionableIndices = items
    .map((entry, idx) => (entry.kind === "separator" || entry.kind === "label" || entry.disabled ? -1 : idx))
    .filter((idx) => idx >= 0);

  const [focusedIdx, setFocusedIdx] = useState<number>(() => actionableIndices[0] ?? -1);
  const itemRefs = useRef<Record<number, HTMLButtonElement | null>>({});

  useEffect(() => {
    if (focusedIdx >= 0) {
      itemRefs.current[focusedIdx]?.focus({ preventScroll: true });
    }
  }, [focusedIdx]);

  const moveFocus = (delta: number) => {
    if (actionableIndices.length === 0) return;
    const pos = Math.max(0, actionableIndices.indexOf(focusedIdx));
    const next = actionableIndices[(pos + delta + actionableIndices.length) % actionableIndices.length]!;
    setFocusedIdx(next);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End" && e.key !== "Escape") {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "ArrowDown") moveFocus(1);
    else if (e.key === "ArrowUp") moveFocus(-1);
    else if (e.key === "Home") {
      if (actionableIndices[0] !== undefined) setFocusedIdx(actionableIndices[0]);
    } else if (e.key === "End") {
      const last = actionableIndices[actionableIndices.length - 1];
      if (last !== undefined) setFocusedIdx(last);
    } else {
      onClose("escape");
    }
  };

  return (
    <div role="menu" aria-label={ariaLabel} onKeyDown={handleKeyDown} className={cn("min-w-[196px] p-1", OVERLAY_SURFACE, className)}>
      {items.map((entry, idx) => {
        if (entry.kind === "separator") {
          return <div key={entry.id} role="separator" className="mx-1 my-1 h-px bg-[var(--eh-border-subtle)]" />;
        }
        if (entry.kind === "label") {
          return (
            <div key={entry.id} className="px-2.5 py-1 text-micro font-medium uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">
              {entry.label}
            </div>
          );
        }
        return (
          <button
            key={entry.id}
            ref={(el) => {
              itemRefs.current[idx] = el;
            }}
            type="button"
            role="menuitem"
            disabled={entry.disabled}
            onMouseEnter={() => {
              if (!entry.disabled) setFocusedIdx(idx);
            }}
            onClick={() => {
              if (entry.disabled) return;
              entry.onSelect();
              onClose("select");
            }}
            className={cn(
              "flex w-full items-center justify-between gap-3 text-left",
              MENU_ITEM,
              "focus:outline-none",
              focusedIdx === idx && "bg-[var(--eh-nav-hover)]",
              entry.danger ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text)]",
              entry.disabled && "pointer-events-none opacity-45",
            )}
          >
            <span className="flex min-w-0 items-center gap-2">
              {entry.icon && <span className="shrink-0 opacity-85">{entry.icon}</span>}
              <span className="flex min-w-0 flex-col">
                <span className="truncate">{entry.label}</span>
                {entry.subtitle && (
                  <span className="truncate text-micro leading-tight font-normal text-[var(--eh-text-muted)]">{entry.subtitle}</span>
                )}
              </span>
            </span>
            {entry.shortcut && (
              <kbd className="inline-flex h-5 shrink-0 items-center rounded-[4px] border border-[var(--eh-border)] px-1.5 text-micro leading-none text-[var(--eh-text-faint)]">
                {entry.shortcut}
              </kbd>
            )}
          </button>
        );
      })}
    </div>
  );
}
