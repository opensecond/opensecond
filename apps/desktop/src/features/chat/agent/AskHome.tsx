import { Suspense, lazy, useMemo, useState, type ReactNode } from "react";
import { DropdownMenu, Icon, type IconName } from "@/design-system/index.ts";
import { clearFirstChat, useIsFirstChat } from "@/features/onboarding/firstChat.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const FirstChatWelcome = lazy(() => import("@/features/onboarding/FirstChatWelcome.tsx").then((m) => ({ default: m.FirstChatWelcome })));
const AskHomeTargetPills = lazy(() => import("./AskHomeTargetPills.tsx"));

export interface AskSuggestion {
  id: string;
  icon: IconName;
  text: string;
}

/** Ask Home suggestions: each one prefills the composer and never sends on its own. */
export const ASK_SUGGESTIONS: readonly AskSuggestion[] = [
  { id: "plan-day", icon: "calendar", text: "Plan my day around my top three tasks" },
  { id: "inbox", icon: "inbox", text: "Triage what came in overnight and draft replies for anything urgent" },
  { id: "notes", icon: "list-checks", text: "Turn this week's notes into tasks with due dates" },
  { id: "approvals", icon: "shield-check", text: "Show me everything waiting on my approval" },
];

export interface AskHomeProps {
  roomId: number;
  roomName: string;
  /** The stacked composer, rendered between the greeting and the tray. */
  composer: ReactNode;
  /** Puts a suggestion into the composer and focuses it. */
  onPrefill: (text: string) => void;
  /** Puts the cursor in the composer (the First Chat's "Start my first task"). */
  onFocusComposer?: () => void;
}

const COLUMN = "mx-auto flex w-full max-w-[calc(var(--container-column)+32px)] flex-col px-[16px]";

const TRAY_BUTTON =
  "inline-flex h-[36px] max-w-[260px] items-center gap-[8px] rounded-[var(--eh-radius-md)] px-[10px] text-body whitespace-nowrap text-[var(--eh-text-muted)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]";

/** The empty room: a calm greeting at 36svh, the stacked composer, a tucked tray, and suggestion rows. */
export function AskHome({ roomId, roomName, composer, onPrefill, onFocusComposer }: AskHomeProps) {
  const store = useWorkspaceStoreApi();
  const rooms = useWorkspace((s) => s.state?.rooms);
  const agents = useWorkspace((s) => s.state?.agents);
  const allNeeds = useWorkspace((s) => s.state?.needs?.total ?? 0);

  const { mainId, roomChoices, own } = useMemo(() => {
    if (!rooms || rooms.length === 0) return { mainId: 1, roomChoices: [] as { id: number; name: string }[], own: undefined };
    const split = listSidebarRooms(rooms, agents);
    const main = split.mainRoom;
    // Inside an external agent's Space, only its own rooms.
    const own = split.agentRooms.find((a) => a.room.id === roomId || a.channels.some((c) => c.id === roomId));
    const choices = (own ? [own.room, ...own.channels] : [...(main ? [main] : []), ...split.openRegularRooms]).map((r) => ({
      id: r.id,
      name: r.name,
    }));
    return { mainId: main?.id ?? 1, roomChoices: choices, own };
  }, [rooms, agents, roomId]);

  const needsTotal = own ? Math.max(own.room.needs, own.agent.pendingApprovals ?? 0) : allNeeds;

  // First Chat after onboarding: the main room opens on a conversational welcome instead of the greeting.
  const firstChat = useIsFirstChat();
  const onboardingState = useWorkspace((s) => s.onboardingState);
  const [dismissedLocally, setDismissedLocally] = useState(false);
  const onboardingNew = Boolean(
    onboardingState && onboardingState.stage === "new" && !onboardingState.dismissed && !onboardingState.completed,
  );
  const showWelcome = !dismissedLocally && (firstChat || onboardingNew) && roomId === mainId;
  const endFirstChat = () => {
    clearFirstChat();
    setDismissedLocally(true);
  };

  const greeting = roomId === mainId ? "What should we work on?" : `What should we work on in ${roomName}?`;

  const composerBlock = (
    <>
      {composer}

      {/*
        The tray tucks 20px under the composer with r12 bottom corners. It sits one tonal step off
        the page: the chat panel paints the content step, so the tray takes the tertiary tint.
      */}
      <div
        data-testid="ask-home-tray"
        className="relative z-0 mx-[20px] -mt-[20px] overflow-clip rounded-b-[var(--eh-radius-card)] bg-[var(--eh-surface-raised)] pt-[20px]"
      >
        <div className="flex h-[44px] items-center gap-[8px] p-[4px]">
          <DropdownMenu
            aria-label="Choose channel"
            items={roomChoices.map((r) => ({
              id: `room-${r.id}`,
              label: r.name,
              icon: <Icon name={r.id === roomId ? "check" : "message"} className="h-4 w-4" />,
              onSelect: () => store.getState().navigate({ kind: "room", roomId: r.id }),
            }))}
            trigger={({ toggle, ...aria }) => (
              <button type="button" data-testid="ask-home-room-picker" onClick={toggle} className={TRAY_BUTTON} {...aria}>
                <Icon name="folder-open" className="h-[20px] w-[20px]" />
                <span className="truncate">{roomName}</span>
                <Icon name="chevron-down" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" />
              </button>
            )}
          />
          <button
            type="button"
            data-testid="ask-home-needs"
            onClick={() => {
              const params = own?.agent.id ? { agentId: own.agent.id } : undefined;
              if (!navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.needsYou, params)) {
                store.getState().navigate({ kind: "approvals", ...(own?.agent.id ? { agentId: own.agent.id } : {}) });
              }
            }}
            className={TRAY_BUTTON}
          >
            <Icon name="zap" className="h-[20px] w-[20px]" />
            <span>Needs you</span>
            {needsTotal > 0 && (
              <span className="inline-flex items-center gap-1.5 text-caption text-[var(--eh-text-faint)] tabular-nums">
                <span aria-hidden="true" className="h-[6px] w-[6px] rounded-full bg-[var(--eh-text)]" />
                {needsTotal}
              </span>
            )}
          </button>
        </div>
        <Suspense fallback={null}>
          <AskHomeTargetPills rooms={rooms} buttonClass={TRAY_BUTTON} />
        </Suspense>
      </div>
    </>
  );

  return (
    <div data-testid="ask-home" className="flex min-h-0 flex-1 flex-col bg-[var(--eh-bg)]">
      <div data-testid="ask-home-scroll" className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <div className={`${COLUMN} ${showWelcome ? "my-auto pt-[24px] pb-[16px]" : "pt-[max(24px,calc(36svh-72px))] pb-[48px]"}`}>
          {showWelcome ? (
            <Suspense fallback={null}>
              <FirstChatWelcome onDone={endFirstChat} onFocusComposer={() => onFocusComposer?.()} />
            </Suspense>
          ) : (
            <h1
              data-testid="ask-home-greeting"
              className="mt-[12px] mb-[36px] text-center text-page-title font-normal text-[var(--eh-text)]"
            >
              {greeting}
            </h1>
          )}

          {!showWelcome && composerBlock}

          <div role="list" aria-label="Suggestions" hidden={showWelcome} className="mt-[28px] flex w-full flex-col">
            {ASK_SUGGESTIONS.map((s, i) => (
              <div role="listitem" key={s.id}>
                <button
                  type="button"
                  data-testid={`ask-suggestion-${s.id}`}
                  onClick={() => onPrefill(s.text)}
                  style={{ animationDelay: `${i * 0.06}s` }}
                  className="eh-rise-in flex min-h-[52px] w-full items-center gap-[12px] rounded-[var(--eh-radius-md)] py-[12px] pr-[8px] pl-[14px] text-left text-chat text-[var(--eh-text)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)]"
                >
                  <Icon name={s.icon} className="h-[24px] w-[24px] text-[var(--eh-text-faint)]" />
                  <span className="min-w-0 flex-1">{s.text}</span>
                </button>
              </div>
            ))}
          </div>
        </div>
      </div>
      {showWelcome && <div className={`${COLUMN} shrink-0 pb-[24px]`}>{composerBlock}</div>}
    </div>
  );
}
