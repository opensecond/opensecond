import { ADD_MODELS_PATHS, type AddModelsPathId } from "@opensecond/client-sync/modelPicker";
import { Button, Dialog, Icon, type IconName } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface AddModelsDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSelectPath?: (pathId: AddModelsPathId) => void;
}

const PATH_ICON: Record<AddModelsPathId, IconName> = {
  sign_in: "user-check",
  api_key: "key",
  local_device: "laptop",
  custom_server: "server",
};

/**
 * Guided 4-path dialog for adding model sources. Always lazy-loaded from `ModelPicker`
 * so none of it enters the desktop entry bundle.
 */
export default function AddModelsDialog({ open, onOpenChange, onSelectPath }: AddModelsDialogProps) {
  const store = useWorkspaceStoreApi();

  const handlePick = (id: AddModelsPathId) => {
    onOpenChange(false);
    if (onSelectPath) {
      onSelectPath(id);
      return;
    }
    const nav = store.getState().navigate;
    if (id === "sign_in") nav({ kind: "appConnect", app: "ai" });
    else if (id === "api_key") nav({ kind: "settings", pane: "credentials" });
    else if (id === "local_device") nav({ kind: "machines" });
    else nav({ kind: "settings", pane: "account" });
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="Add models"
      description="Choose how you want to connect a model provider."
      footer={
        <div className="flex justify-end">
          <Button size="sm" variant="ghost" onClick={() => onOpenChange(false)}>
            Close
          </Button>
        </div>
      }
    >
      <div data-testid="add-models-dialog" className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        {ADD_MODELS_PATHS.map((path) => (
          <button
            key={path.id}
            type="button"
            data-testid={`add-models-path-${path.id}`}
            onClick={() => handlePick(path.id)}
            className="flex flex-col items-start gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-left transition-colors hover:border-[var(--eh-border)] hover:bg-[var(--eh-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            <div className="flex items-center gap-2 text-body font-medium text-[var(--eh-text)]">
              <Icon name={PATH_ICON[path.id]} className="h-4 w-4 text-[var(--eh-text-muted)]" />
              <span>{path.title}</span>
            </div>
            <p className="text-caption text-[var(--eh-text-muted)]">{path.subtitle}</p>
            <div className="mt-auto flex flex-wrap gap-1 pt-1">
              {path.providers.map((name) => (
                <span key={name} className="rounded-full bg-[var(--eh-control-fill)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)]">
                  {name}
                </span>
              ))}
            </div>
          </button>
        ))}
      </div>
    </Dialog>
  );
}
