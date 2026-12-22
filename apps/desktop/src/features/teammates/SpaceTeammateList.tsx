import type { Agent, RoomRow, SpaceView } from "@/api/types.ts";
import { BotIconMark, CastTile, Icon, cn } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import {
  PERSONAL_SPACE_ID,
  calmStatusOf,
  humanRoleSummary,
  newTeammateContext,
  newTeammatePrompt,
  spaceNameOf,
  userSpaces,
  type ChiefOfStaff,
  type SpaceTeammateGroup,
} from "./spaceTeammates.ts";
import type { TeammateChatContext } from "./teammateChatContext.ts";

/** Crisp 14px house (Personal) or briefcase (shared/client) glyph. */
export function SpaceIcon({ personal }: { personal: boolean }) {
  return (
    <svg
      width={14}
      height={14}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.4}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="shrink-0"
    >
      {personal ? (
        <path d="M2.5 7 8 2.5 13.5 7v6a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1z" />
      ) : (
        <>
          <rect x="2" y="4.5" width="12" height="9" rx="1.5" />
          <path d="M5.5 4.5V3a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v1.5" />
        </>
      )}
    </svg>
  );
}

/** Small corner star badge marking the Personal Space main assistant. */
export function LeadStar() {
  return (
    <span aria-hidden="true" className="tm-star">
      <svg width={8} height={8} viewBox="0 0 12 12" fill="currentColor">
        <path d="M6 .8 7.5 4.2l3.7.3-2.8 2.5.9 3.6L6 8.7 2.7 10.6l.9-3.6L.8 4.5l3.7-.3z" />
      </svg>
    </span>
  );
}

export interface SpaceTeammateListProps {
  groups: readonly SpaceTeammateGroup[];
  spaces: readonly SpaceView[];
  rooms: readonly RoomRow[];
  selectedSpaceId: number | null;
  selectedAgentId: string | null;
  chief: ChiefOfStaff;
  layout?: "split" | "embedded";
  showSpacePills?: boolean;
  onSelectSpace: (spaceId: number | null) => void;
  onSelectAgent: (id: string) => void;
  onOpenChat: (roomId: number) => void;
  onOpenAgentChat?: (agent: Agent) => void;
  onNewTeammate: () => void;
  onAskChiefNew?: (prompt: string, context: TeammateChatContext) => void;
}

/** Space-native teammates list matching W11.4L/D in split mode and compact embedded mode inside Settings/Drawer. */
export function SpaceTeammateList({
  groups,
  spaces,
  rooms,
  selectedSpaceId,
  selectedAgentId,
  chief,
  layout = "embedded",
  showSpacePills = layout !== "split",
  onSelectSpace,
  onSelectAgent,
  onOpenChat,
  onOpenAgentChat,
  onNewTeammate,
  onAskChiefNew,
}: SpaceTeammateListProps) {
  const visibleSpaces = userSpaces(spaces);
  const split = layout === "split";
  const renderPills = (showSpacePills || selectedSpaceId !== null || visibleSpaces.length > 2) && visibleSpaces.length > 1;
  const activeSpaceName = spaceNameOf(selectedSpaceId ?? PERSONAL_SPACE_ID, visibleSpaces);

  const listBody = (
    <div className="flex flex-col gap-5" data-testid="space-teammate-list">
      {split && (
        <header>
          <h1 className="wk-h1">
            Your <span className="eh-serif-accent text-[1.12em]">teammates</span>
          </h1>
          <p className="wk-sub">Grouped by Space. Ask {chief.name} to adjust anyone.</p>
        </header>
      )}

      {renderPills && (
        <div role="tablist" aria-label="Spaces" className="flex flex-wrap gap-1.5" data-testid="teammate-space-pills">
          {[{ id: null as number | null, name: "All Spaces" }, ...visibleSpaces.map((s) => ({ id: s.id, name: s.name }))].map((chip) => {
            const active = chip.id === selectedSpaceId;
            return (
              <button
                key={chip.id ?? "all"}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={chip.id === null ? "teammate-space-pill-all" : `teammate-space-pill-${chip.id}`}
                onClick={() => onSelectSpace(chip.id)}
                className={cn(
                  "wk-xs rounded-full border px-3 py-1 font-semibold",
                  active ? "border-[var(--eh-text)] bg-[var(--eh-text)]" : "wk-mt border-[var(--eh-border)] bg-[var(--eh-surface-raised)]",
                )}
                style={active ? { color: "var(--eh-cta-fg)" } : undefined}
              >
                {chip.name}
              </button>
            );
          })}
        </div>
      )}

      {groups.map((group) => (
        <section key={group.spaceId} data-testid={`space-group-${group.spaceId}`} className="flex flex-col gap-1">
          <h3 className="wk-mt flex items-center gap-1.5 px-1.5 pb-1 text-list font-semibold">
            <SpaceIcon personal={group.personal} />
            <span>{group.spaceName}</span>
            <span className="wk-ft wk-num font-medium">{group.teammates.length}</span>
          </h3>
          <div className="flex flex-col gap-1">
            {group.teammates.length === 0 ? (
              <p className="tm-sec wk-meta wk-mt text-center">
                No teammates in {group.spaceName} yet. Tell {chief.name} who you need.
              </p>
            ) : (
              group.teammates.map((agent: Agent) => {
                const isMain = agent.id === "main";
                const active = agent.id === selectedAgentId;
                const dmId = agent.dmRoomId ?? agent.room;
                const room = dmId != null ? rooms.find((r) => r.id === dmId) : undefined;
                const status = calmStatusOf(agent, room);
                const roleLine = humanRoleSummary(agent, group.spaceName);
                const badge = isMain ? "Main assistant" : !agent.enabled ? "Paused" : null;
                return (
                  <div
                    key={agent.id}
                    data-testid={`teammate-row-${agent.id}`}
                    role="button"
                    tabIndex={0}
                    aria-pressed={active}
                    onClick={() => onSelectAgent(agent.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        onSelectAgent(agent.id);
                      }
                    }}
                    className={cn("tm-row", active && "on")}
                  >
                    <span className={cn("relative shrink-0", !agent.enabled && "opacity-70")}>
                      <CastTile
                        role={isMain ? "lead" : castRoleFor({ id: agent.id, name: agent.name })}
                        size={42}
                        radius={12}
                        state={!agent.enabled ? "resting" : "idle"}
                      />
                      {isMain && <LeadStar />}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className={cn("truncate text-row font-semibold", !agent.enabled && "wk-mt")}>{agent.name}</span>
                        {badge && <span className="wk-tg">{badge}</span>}
                      </div>
                      <p className="wk-xs wk-mt truncate">{roleLine}</p>
                      {status?.tone === "needs" && (
                        <div
                          data-testid={`teammate-status-${agent.id}`}
                          className="wk-xs mt-0.5 flex items-center gap-1.5 font-semibold text-[var(--eh-sun-text)]"
                        >
                          <span aria-hidden="true" className="wk-dot sun" />
                          <span className="truncate">{status.label}</span>
                        </div>
                      )}
                    </div>
                    <button
                      type="button"
                      className="wk-btn sm"
                      data-testid={`teammate-chat-${agent.id}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        if (onOpenAgentChat) {
                          onOpenAgentChat(agent);
                        } else if (dmId != null) {
                          onOpenChat(dmId);
                        }
                      }}
                    >
                      Chat
                    </button>
                  </div>
                );
              })
            )}
          </div>
        </section>
      ))}
    </div>
  );

  const footerBar = (
    <button
      type="button"
      className="wk-dash flex h-12 w-full items-center gap-2.5 px-3.5 text-left hover:bg-[var(--eh-hover)]"
      data-testid={onAskChiefNew ? "space-teammates-ask-new" : "space-teammates-new"}
      onClick={() =>
        onAskChiefNew ? onAskChiefNew(newTeammatePrompt(activeSpaceName), newTeammateContext(activeSpaceName)) : onNewTeammate()
      }
    >
      <span className="grid h-6 w-6 shrink-0 place-items-center rounded-full bg-[var(--eh-selected-bg)]">
        <Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />
      </span>
      <span className="min-w-0 flex-1 truncate text-list">
        <b className="font-semibold">New teammate</b>
        <span className="wk-mt"> · Tell {chief.name} who you need</span>
      </span>
      <BotIconMark role="lead" size={22} />
    </button>
  );

  if (split) {
    return (
      <div className="tm-left">
        <div className="min-h-0 flex-1 overflow-y-auto px-5 pt-6 pb-4">{listBody}</div>
        <div className="shrink-0 px-5 pt-3 pb-4">{footerBar}</div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      {listBody}
      {footerBar}
    </div>
  );
}
