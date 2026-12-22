import { Dialog, DialogBody } from "@/design-system/index.ts";
import { TeammateWorkspace } from "@/features/teammates/TeammateWorkspace.tsx";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export interface TeamDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/** Lazy-loaded Space-native Team dialog reusing the calm shared TeammateWorkspace. */
export function TeamDrawer({ open, onOpenChange }: TeamDrawerProps) {
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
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
        <TeammateWorkspace compact initialSpaceId={activeSpaceId || null} onCloseContainer={() => onOpenChange(false)} />
      </DialogBody>
    </Dialog>
  );
}
