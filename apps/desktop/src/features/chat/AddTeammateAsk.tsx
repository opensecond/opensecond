import { Button, CastTile, type TeammateRole } from "@/design-system/index.ts";

export interface AddTeammateAskProps {
  name: string;
  role: TeammateRole;
  /** The chat it would join ("Home & Reno"), or null in a thread, where it joins as a guest. */
  channelLabel: string | null;
  onOnce: () => void;
  onAdd: () => void;
}

/**
 * "Add Guard to Home & Reno?" (W4.3): asked in line, just above the composer, when you @ a teammate who isn't in the chat.
 * "Just this once" keeps the mention only; the sun adds it, and it answers when you @ it from then on.
 */
export function AddTeammateAsk({ name, role, channelLabel, onOnce, onAdd }: AddTeammateAskProps) {
  const title = channelLabel ? `Add ${name} to ${channelLabel}?` : `Invite ${name} to this thread?`;
  return (
    <section
      role="dialog"
      aria-label={title}
      data-testid="mention-add-agent"
      className="mx-auto mb-3 flex w-full max-w-column items-center gap-3.5 rounded-[18px] border border-[var(--eh-border-subtle)] bg-[var(--eh-sidebar-bg)] px-4 py-3.5"
    >
      <CastTile role={role} size={36} radius={11} />
      <div className="min-w-0 flex-1">
        <b className="block text-list font-semibold text-[var(--eh-text)]">{title}</b>
        <p className="mt-0.5 text-meta text-[var(--eh-text-muted)]">
          {channelLabel
            ? "It will read this chat from now on and answer when you @ it. It won\u2019t see your other chats."
            : "It joins as a guest here only, and answers when you @ it."}
        </p>
      </div>
      <Button size="sm" variant="secondary" data-testid="mention-add-agent-once" onClick={onOnce}>
        Just this once
      </Button>
      <Button size="sm" variant="yes" data-testid="mention-add-agent-confirm" onClick={onAdd}>
        {channelLabel ? `Yes, add ${name}` : `Yes, invite ${name}`}
      </Button>
    </section>
  );
}
