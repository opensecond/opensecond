import type { PinnedMessage } from "@/api/types.ts";
import { Badge, Button, Popover, useToast, Icon } from "@/design-system/index.ts";

export interface PinnedMessagesBarProps {
  roomId: number;
  pinned: readonly PinnedMessage[];
  variant?: "bar" | "pill";
  onJumpToMessage: (messageId: number) => void;
  onUnpinMessage: (messageId: number) => Promise<void>;
}

/** Compact header pill (or bar) + popover displaying a room's pinned messages newest-pinned first. */
export function PinnedMessagesBar({ pinned, variant = "pill", onJumpToMessage, onUnpinMessage }: PinnedMessagesBarProps) {
  const { pushToast } = useToast();

  if (pinned.length === 0) return null;

  const latest = pinned[0]!;

  const popoverPanel = (close: () => void) => (
    <div data-testid="pinned-messages-popover" className="flex w-[360px] max-w-[90vw] flex-col gap-2">
      <div className="flex items-center justify-between border-b border-[var(--eh-border-subtle)] pb-1.5">
        <span className="text-caption font-semibold text-[var(--eh-text)]">Pinned in this room</span>
        <span className="text-micro text-[var(--eh-text-faint)]">{pinned.length} total</span>
      </div>
      <div className="flex max-h-[280px] flex-col gap-1.5 overflow-y-auto">
        {pinned.map((entry) => (
          <div
            key={entry.id}
            className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5"
          >
            <div className="flex items-center justify-between text-micro text-[var(--eh-text-faint)]">
              <span>{entry.mine ? "You" : "Ember"}</span>
              <span>#{entry.id}</span>
            </div>
            <p className="line-clamp-3 text-caption leading-[1.45] text-[var(--eh-text)]">{entry.text}</p>
            <div className="flex items-center justify-end gap-1.5">
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="arrow-up-right" className="h-3 w-3" />}
                onClick={() => {
                  close();
                  onJumpToMessage(entry.id);
                }}
              >
                Jump
              </Button>
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="pin-off" className="h-3 w-3" />}
                onClick={() => {
                  onUnpinMessage(entry.id).catch((err) => {
                    pushToast({
                      title: "Could not unpin message",
                      description: err instanceof Error ? err.message : "Request failed",
                      tone: "danger",
                    });
                  });
                }}
              >
                Unpin
              </Button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );

  if (variant === "pill") {
    return (
      <div data-testid="pinned-messages-bar" className="inline-flex shrink-0 items-center">
        <Popover
          align="start"
          trigger={({ toggle, ...aria }) => (
            <button
              type="button"
              onClick={toggle}
              aria-label={`View ${pinned.length} pinned message${pinned.length === 1 ? "" : "s"}`}
              className="inline-flex h-6 items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)]/80 px-2 text-caption font-medium text-[var(--eh-text-muted)] transition-colors duration-150 hover:border-[var(--eh-border)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
              {...aria}
            >
              <Icon name="pin" weight="fill" className="h-3 w-3 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
              <span className="tabular-nums">{pinned.length} pinned</span>
            </button>
          )}
        >
          {popoverPanel}
        </Popover>
      </div>
    );
  }

  return (
    <div
      data-testid="pinned-messages-bar"
      className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-5 py-1.5"
    >
      <Popover
        align="start"
        trigger={({ toggle, ...aria }) => (
          <button
            type="button"
            onClick={toggle}
            aria-label={`View ${pinned.length} pinned message${pinned.length === 1 ? "" : "s"}`}
            className="flex min-w-0 flex-1 items-center gap-2 rounded-[var(--eh-radius-sm)] px-1.5 py-0.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
            {...aria}
          >
            <Icon name="pin" weight="fill" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
            <span className="text-caption font-semibold text-[var(--eh-text)]">Pinned</span>
            <span className="truncate text-caption text-[var(--eh-text-muted)]">{latest.text}</span>
            <Badge tone="accent" variant="soft">
              {pinned.length}
            </Badge>
          </button>
        )}
      >
        {popoverPanel}
      </Popover>

      <Button size="sm" variant="ghost" onClick={() => onJumpToMessage(latest.id)} className="shrink-0">
        Jump
      </Button>
    </div>
  );
}
