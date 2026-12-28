import { registerDesktopToastSink } from "@/plugins/desktopToastSink.ts";
import { Icon } from "./Icon.tsx";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";

export type ToastTone = "info" | "success" | "warn" | "danger";

export interface ToastInput {
  title: string;
  description?: string;
  tone?: ToastTone;
  durationMs?: number;
  action?: { label: string; onClick: () => void };
}

interface ToastItem extends ToastInput {
  id: string;
  tone: ToastTone;
}

interface ToastContextValue {
  pushToast: (toast: ToastInput) => string;
  dismissToast: (id: string) => void;
}

const ToastContext = createContext<ToastContextValue | null>(null);

const TONE_ICON = {
  info: <Icon name="info" weight="duotone" className="h-4 w-4 text-[var(--eh-info)]" aria-hidden="true" />,
  success: <Icon name="check-circle" weight="duotone" className="h-4 w-4 text-[var(--eh-success)]" aria-hidden="true" />,
  warn: <Icon name="triangle-alert" weight="duotone" className="h-4 w-4 text-[var(--eh-warn)]" aria-hidden="true" />,
  danger: <Icon name="alert-circle" weight="duotone" className="h-4 w-4 text-[var(--eh-danger)]" aria-hidden="true" />,
} as const;

/** Provides non-blocking transient status notifications with hover pause and dismiss controls. */
export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const timers = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());
  const nextId = useRef(1);

  useEffect(() => {
    const activeTimers = timers.current;
    return () => {
      for (const timer of activeTimers.values()) {
        clearTimeout(timer);
      }
      activeTimers.clear();
    };
  }, []);

  const dismissToast = useCallback((id: string) => {
    const existing = timers.current.get(id);
    if (existing) {
      clearTimeout(existing);
      timers.current.delete(id);
    }
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const scheduleDismiss = useCallback(
    (id: string, durationMs: number) => {
      if (durationMs <= 0) return;
      const existing = timers.current.get(id);
      if (existing) clearTimeout(existing);
      const timer = setTimeout(() => dismissToast(id), durationMs);
      timers.current.set(id, timer);
    },
    [dismissToast],
  );

  const pushToast = useCallback(
    (input: ToastInput) => {
      const id = `toast-${nextId.current++}`;
      const durationMs = input.durationMs ?? 4200;
      const item: ToastItem = { ...input, id, tone: input.tone ?? "info" };
      setToasts((prev) => [...prev.slice(-3), item]);
      scheduleDismiss(id, durationMs);
      return id;
    },
    [scheduleDismiss],
  );

  useEffect(() => registerDesktopToastSink(pushToast), [pushToast]);

  const value = useMemo(() => ({ pushToast, dismissToast }), [pushToast, dismissToast]);

  return (
    <ToastContext.Provider value={value}>
      {children}
      <div
        aria-live="polite"
        aria-label="Notifications"
        className="pointer-events-none fixed right-4 bottom-4 z-[60] flex w-[340px] max-w-[calc(100vw-2rem)] flex-col gap-2"
      >
        {toasts.map((item) => (
          <div
            key={item.id}
            role="status"
            onMouseEnter={() => {
              const timer = timers.current.get(item.id);
              if (timer) clearTimeout(timer);
            }}
            onMouseLeave={() => scheduleDismiss(item.id, item.durationMs ?? 4200)}
            className={cn(
              "pointer-events-auto flex items-start gap-2.5 rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-3 text-[var(--eh-text)] shadow-[var(--eh-shadow-lg)]",
            )}
          >
            <span className="mt-0.5 shrink-0">{TONE_ICON[item.tone]}</span>
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="text-list font-semibold text-[var(--eh-text)]">{item.title}</div>
              {item.description && <div className="text-caption text-[var(--eh-text-muted)]">{item.description}</div>}
              {item.action && (
                <button
                  type="button"
                  onClick={() => {
                    item.action?.onClick();
                    dismissToast(item.id);
                  }}
                  className="mt-1 self-start text-caption font-semibold text-[var(--eh-text)] underline-offset-4 hover:underline"
                >
                  {item.action.label}
                </button>
              )}
            </div>
            <button
              type="button"
              aria-label="Dismiss notification"
              onClick={() => dismissToast(item.id)}
              className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
            >
              <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}

/** Dispatches and dismisses transient toast notifications. */
export function useToast(): ToastContextValue {
  const ctx = useContext(ToastContext);
  if (!ctx) throw new Error("useToast must be used within ToastProvider");
  return ctx;
}
