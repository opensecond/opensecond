import { useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { MenuList, type MenuEntry } from "./MenuList.tsx";
import { floatingStyle, renderPortal, useFloatingDismiss, useFloatingPosition } from "./useFloatingPosition.ts";

export interface ContextMenuProps {
  items: readonly MenuEntry[] | (() => readonly MenuEntry[]);
  children: ReactNode;
  className?: string;
  "aria-label"?: string;
}

/** Portaled right-click and keyboard (`Shift+F10` / `ContextMenu`) menu clamped safely inside the viewport. */
export function ContextMenu({ items, children, className, "aria-label": ariaLabel }: ContextMenuProps) {
  const [openMenu, setOpenMenu] = useState<{ x: number; y: number; resolved: readonly MenuEntry[] } | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const open = Boolean(openMenu);

  const position = useFloatingPosition({
    open,
    anchorPoint: openMenu,
    panelRef: menuRef,
    offset: 0,
  });

  const closeMenu = () => {
    const prev = openerRef.current;
    openerRef.current = null;
    setOpenMenu(null);
    if (prev?.isConnected) prev.focus({ preventScroll: true });
  };

  useFloatingDismiss({
    open,
    panelRef: menuRef,
    onDismiss: closeMenu,
    dismissOnScroll: true,
  });

  const handleContextMenu = (e: MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    openerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const resolved = typeof items === "function" ? items() : items;
    setOpenMenu({ x: e.clientX, y: e.clientY, resolved });
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      e.stopPropagation();
      const target = e.target instanceof HTMLElement ? e.target : e.currentTarget;
      openerRef.current = target;
      const rect = target.getBoundingClientRect();
      const resolved = typeof items === "function" ? items() : items;
      setOpenMenu({ x: Math.round(rect.left + 24), y: Math.round(rect.top + Math.min(rect.height, 36)), resolved });
    }
  };

  const menuNode = openMenu ? (
    <div
      ref={menuRef}
      data-floating-side={position?.side ?? "bottom"}
      style={floatingStyle(position, { fallback: openMenu })}
      className="eh-no-drag fixed z-[70]"
    >
      <MenuList items={openMenu.resolved} aria-label={ariaLabel} onClose={closeMenu} />
    </div>
  ) : null;

  return (
    <div onContextMenu={handleContextMenu} onKeyDown={handleKeyDown} className={className}>
      {children}
      {renderPortal(menuNode)}
    </div>
  );
}
