import { buildSendOptions, type ScheduledMessageItem, type SendOption } from "@opensecond/client-sync/scheduledAndGestures";
import { useEffect, useRef } from "react";
import { Icon } from "@/design-system/index.ts";
import { ScheduledMessagesTray } from "./ScheduledMessagesTray.tsx";

export { ScheduledMessagesTray };
export { cancelScheduledItem, fetchScheduledItems, pullBackRoomMessage, scheduleTalkSend } from "./phase5Actions.ts";

export interface SendOptionsPopoverProps {
  isBusy: boolean;
  scheduled: readonly ScheduledMessageItem[];
  onSendWithMode: (mode?: "interrupt" | "queue") => void;
  onScheduleSend: (sendAt: string) => void;
  onCancelScheduled: (id: number) => void;
  onClose: () => void;
}

function optionIcon(opt: SendOption) {
  if (opt.id === "tonight") return "moon";
  if (opt.id === "after_this") return "list-end";
  return opt.mode === "interrupt" ? "zap" : "arrow-up";
}

/** Lazy Send Options popover (Now / After this one / Tonight) with pending scheduled messages. */
export function SendOptionsPopover({
  isBusy,
  scheduled,
  onSendWithMode,
  onScheduleSend,
  onCancelScheduled,
  onClose,
}: SendOptionsPopoverProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const options = buildSendOptions(isBusy);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onDown);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onDown);
    };
  }, [onClose]);

  return (
    <div
      ref={ref}
      role="menu"
      aria-label="Send options"
      data-testid="send-options-popover"
      className="absolute right-0 bottom-full z-50 mb-2 w-[260px] rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-2 shadow-[var(--eh-shadow-md)]"
    >
      <div className="flex flex-col gap-0.5">
        {options.map((opt) => (
          <button
            key={opt.id}
            type="button"
            role="menuitem"
            data-testid={`send-option-${opt.id}`}
            onClick={() => {
              if (opt.id === "tonight" && opt.sendAt) onScheduleSend(opt.sendAt);
              else onSendWithMode(opt.mode);
              onClose();
            }}
            className="flex w-full items-center gap-2 rounded-[var(--eh-radius-md)] px-2 py-1.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
          >
            <Icon name={optionIcon(opt)} className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
            <span className="min-w-0 flex-1">
              <span className="block text-caption font-medium text-[var(--eh-text)]">{opt.label}</span>
              <span className="block text-micro text-[var(--eh-text-faint)]">{opt.detail}</span>
            </span>
          </button>
        ))}
      </div>
      <ScheduledMessagesTray items={scheduled} onCancel={onCancelScheduled} compact />
    </div>
  );
}
