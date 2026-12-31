import {
  formatMemoryAttributionLine,
  parseActionPromptBlock,
  parseBotHatchedBlock,
  parseSpawnedThreadBlock,
  type ActionPromptButtonData,
  type MemoryAttributionItem,
} from "@opensecond/client-sync/mentionsAndActions";
import { useState } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import { Badge, Button, Icon, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const CARD = "overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]";

interface ResolveActionPromptResponse {
  block: { resolvedLabel?: string | null };
}

/** Compact inline prompt with 1-tap action buttons resolved via `POST /api/messages/{id}/actions/{actionId}`. */
export function ActionPromptCard({ payload, messageId }: { payload: unknown; messageId?: number }) {
  const data = parseActionPromptBlock({ kind: "action_prompt", payload });
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [localResolved, setLocalResolved] = useState<string | null>(null);

  if (!data) return null;
  const resolvedLabel = localResolved ?? data.resolvedLabel ?? null;

  const choose = async (action: ActionPromptButtonData) => {
    if (busyId || resolvedLabel) return;
    if (!client?.transport || typeof messageId !== "number" || messageId <= 0) {
      setLocalResolved(action.label);
      return;
    }
    setBusyId(action.id);
    try {
      const path = `messages/${encodeURIComponent(String(messageId))}/actions/${encodeURIComponent(action.id)}`;
      const res = await client.transport.post<ResolveActionPromptResponse>(path, { label: action.label });
      setLocalResolved(res.block.resolvedLabel ?? action.label);
    } catch (err) {
      pushToast({ title: "Could not apply action", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div data-testid="action-prompt-block" className={cn(CARD, "flex flex-col gap-2 px-3.5 py-2.5")}>
      <div className="text-list text-[var(--eh-text)]">{data.prompt}</div>
      {resolvedLabel ? (
        <div
          data-testid="action-prompt-resolved"
          className="inline-flex items-center gap-1.5 text-caption font-medium text-[var(--eh-success-text)]"
        >
          <Icon name="check" className="h-3.5 w-3.5 shrink-0" />
          <span>{resolvedLabel}</span>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-2">
          {data.actions.map((action) => (
            <Button
              key={action.id}
              size="sm"
              variant={action.style === "primary" ? "primary" : action.style === "danger" ? "danger" : "secondary"}
              loading={busyId === action.id}
              disabled={busyId !== null && busyId !== action.id}
              data-testid={`action-prompt-btn-${action.id}`}
              onClick={() => {
                choose(action).catch(() => undefined);
              }}
            >
              {action.label}
            </Button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Inline card pointing to a spawned thread room (`"On it, in its own thread"`). */
export function SpawnedThreadCard({ payload, onNavigate }: { payload: unknown; onNavigate: (route: DesktopRoute) => void }) {
  const data = parseSpawnedThreadBlock({ kind: "spawned_thread", payload });
  if (!data) return null;
  const tone = data.status === "done" ? "success" : data.status === "blocked" || data.status === "failed" ? "danger" : "neutral";
  return (
    <button
      type="button"
      data-testid="spawned-thread-block"
      onClick={() => onNavigate({ kind: "room", roomId: data.threadId })}
      className={cn(CARD, "flex w-full items-center gap-3 px-3.5 py-2.5 text-left transition-colors hover:bg-[var(--eh-surface-raised)]")}
    >
      <Icon name="git-branch" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
      <span className="min-w-0 flex-1">
        <span className="block text-caption text-[var(--eh-text-faint)]">On it, in its own thread</span>
        <span className="flex flex-wrap items-center gap-2">
          <span className="truncate text-list font-semibold text-[var(--eh-text)]">{data.title}</span>
          <Badge tone={tone}>{data.status}</Badge>
          {data.agentName && <span className="text-caption text-[var(--eh-text-muted)]">{data.agentName}</span>}
        </span>
        {data.summary && <span className="block truncate text-caption text-[var(--eh-text-muted)]">{data.summary}</span>}
      </span>
      <Icon name="arrow-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />
    </button>
  );
}

/** Inline confirmation card rendered after hatching a new bot. */
export function BotHatchedCard({
  payload,
  onNavigate,
  onLater,
  testIdPrefix = "bot-hatched",
}: {
  payload: unknown;
  onNavigate: (route: DesktopRoute) => void;
  onLater?: () => void;
  testIdPrefix?: string;
}) {
  const data = parseBotHatchedBlock({ kind: "bot_hatched", payload });
  const [dismissed, setDismissed] = useState(false);
  if (!data) return null;
  return (
    <div
      data-testid={testIdPrefix === "bot-hatched" ? "bot-hatched-block" : testIdPrefix}
      className={cn(CARD, "flex flex-col gap-2.5 px-3.5 py-3")}
    >
      <div className="flex items-center gap-3">
        <span
          className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-[var(--eh-cta)] text-list font-semibold text-[var(--eh-cta-fg)]"
          style={data.accent ? { backgroundColor: data.accent } : undefined}
        >
          {data.avatar?.trim() || data.name.charAt(0).toUpperCase()}
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">{data.name}</div>
          <div className="text-caption text-[var(--eh-text-muted)]">{data.purpose}</div>
        </div>
      </div>
      {!dismissed && (
        <div className="flex flex-wrap items-center gap-2">
          {data.suggestedConnector && (
            <Button
              size="sm"
              variant="secondary"
              data-testid={`${testIdPrefix}-connect`}
              iconLeft={<Icon name="plug" className="h-3.5 w-3.5" />}
              onClick={() => onNavigate({ kind: "connections" })}
            >
              Connect
            </Button>
          )}
          {typeof data.dmRoomId === "number" && (
            <Button
              size="sm"
              variant="primary"
              data-testid={`${testIdPrefix}-open-chat`}
              onClick={() => onNavigate({ kind: "room", roomId: data.dmRoomId! })}
            >
              Open chat
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            data-testid={`${testIdPrefix}-later`}
            onClick={() => (onLater ? onLater() : setDismissed(true))}
          >
            Later
          </Button>
        </div>
      )}
    </div>
  );
}

/** Subtle tappable footer surfacing recalled memory provenance. */
export function MemoryAttributionLine({
  items,
  onNavigate,
}: {
  items: readonly MemoryAttributionItem[];
  onNavigate: (route: DesktopRoute) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const label = formatMemoryAttributionLine(items);
  if (!label) return null;
  const firstRoomId = items[0]?.roomId;
  const snippet = items.find((i) => i.snippet?.trim())?.snippet?.trim();
  return (
    <div className="flex flex-col gap-1 pt-0.5">
      <button
        type="button"
        data-testid="memory-attribution-line"
        onClick={() => (firstRoomId && firstRoomId > 0 ? onNavigate({ kind: "room", roomId: firstRoomId }) : setExpanded((v) => !v))}
        className="inline-flex w-fit items-center gap-1 text-caption text-[var(--eh-text-faint)] hover:text-[var(--eh-text-muted)]"
      >
        <Icon name="history" className="h-3 w-3 shrink-0" />
        <span>{label}</span>
      </button>
      {expanded && snippet && (
        <div
          data-testid="memory-attribution-preview"
          className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5 text-caption text-[var(--eh-text-muted)]"
        >
          {snippet}
        </div>
      )}
    </div>
  );
}
