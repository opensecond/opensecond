import { Icon } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { NodeContextPanel } from "./NodeContextPanel.tsx";

export interface NodeDetailsViewProps {
  roomId: number;
}

/** Distilled Node Card and Sideways Links view. */
export function NodeDetailsView({ roomId }: NodeDetailsViewProps) {
  const roomName = useWorkspace((s) => s.state?.rooms?.find((r) => r.id === roomId)?.name ?? `Room #${roomId}`);

  return (
    <div data-testid="node-details-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[780px] flex-col gap-5">
        <div className="flex items-center gap-2.5">
          <Icon name="layers" className="h-5 w-5 text-[var(--eh-text)]" />
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{roomName} · Node card &amp; links</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">
              Distill current goals, interfaces, and sideways dependencies across rooms.
            </p>
          </div>
        </div>

        <NodeContextPanel roomId={roomId} />
      </div>
    </div>
  );
}
