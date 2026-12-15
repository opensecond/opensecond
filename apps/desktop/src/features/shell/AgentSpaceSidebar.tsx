import { Badge, Icon, LivingEmberMark } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { navRoomOf, useLiveWorkInput } from "./liveAgentWork.ts";
import { Count, FocalRow, NAV_ICON, NavRow, SidebarBox, SidebarFooter, SidebarGroup, SidebarHeader } from "./sidebarParts.tsx";
import { channelIcon } from "./channels.ts";
import { agentSubtitle, isPaused } from "./sidebarRooms.ts";
import type { Space } from "./spaces.ts";

/**
 * The sidebar inside an external agent's Space: what it waits on you for, its chat, the rooms under it and the pages that
 * govern it. Nothing of Personal shows here: no rooms, no Tasks, not your assistant.
 */
export function AgentSpaceSidebar({ isMac, space }: { isMac: boolean; space: Space }) {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const input = useLiveWorkInput();
  const { agent, room, channels, needs } = space;
  const agentId = agent.id;
  const openRoom = route.kind === "room" ? route.roomId : navRoomOf(route, input);
  const { navigate, selectRoom } = store.getState();

  return (
    <SidebarBox>
      <SidebarHeader isMac={isMac}>
        <span className="flex min-w-0 items-center gap-2 px-2">
          <span data-testid="space-name" className="truncate text-body font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
            {agent.name}
          </span>
          <Badge tone="neutral">External</Badge>
        </span>
      </SidebarHeader>

      <div className="flex flex-1 flex-col gap-3.5 overflow-y-auto px-2 pt-2 pb-3">
        <div className="flex flex-col gap-px">
          <NavRow
            data-testid="space-nav-needs"
            title="Needs You"
            selected={route.kind === "needs"}
            leading={<Icon name="inbox" className={NAV_ICON} />}
            trailing={<Count value={needs} waiting />}
            onClick={() => navigate({ kind: "needs", agentId })}
          />
          <FocalRow
            data-testid="space-nav-chat"
            title={agent.name}
            subtitle={agentSubtitle(agent, room) ?? "Idle"}
            leading={room.busy ? <LivingEmberMark size={16} state="working" /> : <Icon name="bot" className={NAV_ICON} />}
            unread={room.unread > 0}
            selected={openRoom === room.id}
            onClick={() => selectRoom(room.id)}
          />
        </div>

        {channels.length > 0 && (
          <SidebarGroup id="space-channels" title="Channels" count={channels.length} data-testid="space-channels">
            {channels.map((c) => (
              <NavRow
                key={c.id}
                data-testid={`space-room-${c.id}`}
                title={c.name}
                subtitle={isPaused(c) ? "Paused" : undefined}
                leading={c.busy ? <LivingEmberMark size={14} state="working" /> : <Icon name={channelIcon(c)} className={NAV_ICON} />}
                unread={c.unread > 0}
                trailing={c.needs > 0 ? <Count value={c.needs} waiting /> : undefined}
                selected={openRoom === c.id}
                onClick={() => selectRoom(c.id)}
              />
            ))}
          </SidebarGroup>
        )}

        <SidebarGroup id="space-governance" title="Governance" data-testid="space-governance">
          <NavRow
            data-testid="space-nav-approvals"
            title="Approvals"
            selected={route.kind === "approvals" || route.kind === "approval"}
            leading={<Icon name="shield-check" className={NAV_ICON} />}
            onClick={() => navigate({ kind: "approvals", agentId })}
          />
          <NavRow
            data-testid="space-nav-policies"
            title="Policies"
            leading={<Icon name="sliders" className={NAV_ICON} />}
            onClick={() => navigate({ kind: "settings", pane: "agents", agentId })}
          />
          <NavRow
            data-testid="space-nav-activity"
            title="Activity"
            leading={<Icon name="activity" className={NAV_ICON} />}
            onClick={() => navigate({ kind: "settings", pane: "activity" })}
          />
        </SidebarGroup>
      </div>

      <SidebarFooter />
    </SidebarBox>
  );
}
