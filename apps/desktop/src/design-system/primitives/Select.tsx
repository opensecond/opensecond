import { Icon } from "./Icon.tsx";
import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { floatingStyle, renderPortal, useFloatingDismiss, useFloatingPosition } from "./useFloatingPosition.ts";
import { FIELD_EDGE_SELF, FIELD_LABEL, MENU_ITEM, OVERLAY_SURFACE } from "./fieldLook.ts";

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  description?: string;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface SelectProps<T extends string> {
  options: readonly SelectOption<T>[];
  value: T;
  onChange: (value: T) => void;
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  className?: string;
}

/** Accessible custom select menu with portaled listbox, full keyboard arrow navigation, and viewport clamping. */
export function Select<T extends string>({
  options,
  value,
  onChange,
  label,
  placeholder = "Choose…",
  disabled = false,
  className,
}: SelectProps<T>) {
  const selectedIdx = () =>
    Math.max(
      0,
      options.findIndex((o) => o.value === value),
    );
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState<number>(selectedIdx);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const panelRef = useRef<HTMLUListElement | null>(null);
  const triggerId = useId();
  const listboxId = useId();
  const position = useFloatingPosition({
    open,
    anchorRef: triggerRef,
    panelRef,
    side: "bottom",
    align: "start",
    matchAnchorWidth: true,
  });

  useFloatingDismiss({ open, rootRef, panelRef, onDismiss: () => setOpen(false) });

  const selectedOption = options.find((o) => o.value === value);

  const moveActive = (delta: number) => {
    const enabled = options.map((opt, i) => ({ opt, i })).filter((x) => !x.opt.disabled);
    if (enabled.length === 0) return;
    const pos = Math.max(
      0,
      enabled.findIndex((x) => x.i === activeIndex),
    );
    setActiveIndex(enabled[(pos + delta + enabled.length) % enabled.length]!.i);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      setActiveIndex(selectedIdx());
      setOpen(true);
      return;
    }
    if (!open) return;

    if (e.key === "ArrowDown") {
      e.preventDefault();
      moveActive(1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      moveActive(-1);
    } else if (e.key === "Home") {
      e.preventDefault();
      const first = options.findIndex((o) => !o.disabled);
      if (first >= 0) setActiveIndex(first);
    } else if (e.key === "End") {
      e.preventDefault();
      for (let i = options.length - 1; i >= 0; i -= 1) {
        if (!options[i]?.disabled) {
          setActiveIndex(i);
          break;
        }
      }
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      const target = options[activeIndex];
      if (target && !target.disabled) {
        onChange(target.value);
        setOpen(false);
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      setOpen(false);
    }
  };

  const listboxNode = open ? (
    <ul
      id={listboxId}
      ref={panelRef}
      role="listbox"
      data-floating-side={position?.side ?? "bottom"}
      style={floatingStyle(position, { matchWidth: true })}
      className={cn("eh-no-drag fixed z-[70] max-h-60 overflow-auto p-1", OVERLAY_SURFACE)}
    >
      {options.map((option, idx) => {
        const isSelected = option.value === value;
        const isActive = idx === activeIndex;
        return (
          <li
            key={option.value}
            role="option"
            aria-selected={isSelected}
            aria-disabled={option.disabled || undefined}
            onMouseEnter={() => setActiveIndex(idx)}
            onClick={() => {
              if (option.disabled) return;
              onChange(option.value);
              setOpen(false);
            }}
            className={cn(
              "flex cursor-pointer items-center justify-between gap-2",
              MENU_ITEM,
              isActive && "bg-[var(--eh-nav-hover)]",
              isSelected && "bg-[var(--eh-selected-bg)] font-medium text-[var(--eh-text)]",
              option.disabled && "pointer-events-none opacity-45",
            )}
          >
            <span className="flex min-w-0 items-center gap-2">
              {option.icon}
              <span className="flex min-w-0 flex-col">
                <span className="truncate">{option.label}</span>
                {option.description && (
                  <span className="truncate text-caption font-normal text-[var(--eh-text-muted)]">{option.description}</span>
                )}
              </span>
            </span>
            {isSelected && <Icon name="check" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />}
          </li>
        );
      })}
    </ul>
  ) : null;

  return (
    <div ref={rootRef} className={cn("relative flex w-full flex-col gap-1.5", className)}>
      {label && (
        <label htmlFor={triggerId} className={FIELD_LABEL}>
          {label}
        </label>
      )}
      <button
        id={triggerId}
        ref={triggerRef}
        type="button"
        disabled={disabled}
        role="combobox"
        aria-expanded={open}
        aria-controls={listboxId}
        aria-haspopup="listbox"
        onClick={() => {
          setActiveIndex(selectedIdx());
          setOpen((prev) => !prev);
        }}
        onKeyDown={handleKeyDown}
        className={cn(
          "flex h-8 w-full items-center justify-between gap-2 rounded-full border bg-transparent pr-3 pl-3.5 text-left text-list text-[var(--eh-text)] transition-colors",
          FIELD_EDGE_SELF,
          "focus-visible:outline-none",
          "disabled:pointer-events-none disabled:opacity-50",
        )}
      >
        <span className="flex min-w-0 items-center gap-2 truncate">
          {selectedOption?.icon}
          <span className={cn("truncate", !selectedOption && "text-[var(--eh-text-faint)]")}>
            {selectedOption ? selectedOption.label : placeholder}
          </span>
        </span>
        <Icon
          name="chevron-down"
          className={cn("h-4 w-4 shrink-0 text-[var(--eh-text-faint)] transition-transform", open && "rotate-180")}
          aria-hidden="true"
        />
      </button>

      {renderPortal(listboxNode)}
    </div>
  );
}
