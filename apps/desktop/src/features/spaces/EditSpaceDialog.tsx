import { useEffect, useRef, useState } from "react";
import type { SpaceView } from "@/api/types.ts";
import { Button, Dialog, DialogBody, Input, Textarea, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { updatePreviewSpace } from "@/features/connections/previewMultiAccount.ts";

function toSpaceSlug(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[\s_]+/g, "-")
    .replace(/[^a-z0-9-]/g, "")
    .replace(/-{2,}/g, "-")
    .replace(/^-+/, "")
    .slice(0, 40);
}

export interface EditSpaceDialogProps {
  space: SpaceView | null;
  onClose: () => void;
  onSaved?: () => void;
}

/** Monochrome dialog for editing a Space's name, slug, and description. */
export function EditSpaceDialog({ space, onClose, onSaved }: EditSpaceDialogProps) {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [description, setDescription] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!space) return undefined;
    setName(space.name);
    setSlug(space.slug ?? "");
    setDescription(space.description ?? "");
    setError(null);
    const t = setTimeout(() => nameRef.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [space]);

  const cleanName = name.trim();
  const cleanSlug = toSpaceSlug(slug).replace(/-+$/, "");
  const canSave = Boolean(space) && cleanName.length > 0 && cleanName.length <= 80 && !saving;

  const submit = async () => {
    if (!space || !canSave) return;
    setSaving(true);
    setError(null);
    try {
      if (!isPreview && client) {
        await store.getState().updateSpace(space.id, {
          name: cleanName,
          slug: cleanSlug || "",
          description: description.trim().slice(0, 500),
        });
      } else {
        updatePreviewSpace(space.id, {
          name: cleanName,
          slug: cleanSlug || null,
          description: description.trim().slice(0, 500) || null,
        });
      }
      pushToast({ tone: "success", title: "Space updated", description: cleanName });
      onSaved?.();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not update space.");
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={Boolean(space)}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      size="sm"
      title={space ? `Edit ${space.name}` : "Edit space"}
      description="Update how this space is labeled across your apps and projects."
      data-testid="edit-space-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="edit-space-save"
            disabled={!canSave}
            loading={saving}
            onClick={() => {
              submit().catch(() => undefined);
            }}
          >
            Save changes
          </Button>
        </>
      }
    >
      <DialogBody>
        <Input
          ref={nameRef}
          label="Name"
          aria-label="Space name"
          data-testid="edit-space-name"
          maxLength={80}
          value={name}
          onChange={(e) => setName(e.target.value)}
          error={error ?? undefined}
        />
        <Input
          label="Short name (optional)"
          aria-label="Space slug"
          data-testid="edit-space-slug"
          value={slug}
          onChange={(e) => setSlug(toSpaceSlug(e.target.value))}
        />
        <Textarea
          label="Description (optional)"
          aria-label="Space description"
          data-testid="edit-space-description"
          maxLength={500}
          value={description}
          onChange={(e) => setDescription(e.target.value)}
          autoGrow
          maxRows={4}
        />
      </DialogBody>
    </Dialog>
  );
}
