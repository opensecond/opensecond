import { Dialog, DialogBody } from "@/design-system/index.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export interface TeamDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/** Lazy-loaded Space-native Team dialog reusing `@opensecond/ext-agents/desktop`'s TeammateWorkspace. */
export function TeamDrawer({ open, onOpenChange }: TeamDrawerProps) {
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const agentsRuntime = useAgentsRuntime();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      title="Teammates"
      description="Organized by Space. Tap a teammate to adjust or message them."
      data-testid="team-drawer-dialog"
    >
      <DialogBody className="flex max-h-[68vh] flex-col gap-3 overflow-y-auto">
        {agentsRuntime ? (
          <agentsRuntime.TeammateWorkspace compact initialSpaceId={activeSpaceId || null} onCloseContainer={() => onOpenChange(false)} />
        ) : (
          <p className="py-4 text-caption text-[var(--eh-text-muted)]">
            Enable Bots &amp; Teammates in Settings &gt; Extensions to manage teammates.
          </p>
        )}
      </DialogBody>
    </Dialog>
  );
}
