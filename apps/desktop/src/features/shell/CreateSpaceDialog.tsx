import { useEffect, useRef, useState } from "react";
import { Button, Dialog, DialogBody, Input, Textarea, useToast } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

function toSpaceSlug(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[\s_]+/g, "-")
    .replace(/[^a-z0-9-]/g, "")
    .replace(/-{2,}/g, "-")
    .replace(/^-+/, "")
    .slice(0, 40);
}

export interface CreateSpaceDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated?: (spaceId: number) => void;
}

/** Lazy-loaded monochrome dialog for creating a shared Space (`POST /api/spaces`). */
export function CreateSpaceDialog({ open, onOpenChange, onCreated }: CreateSpaceDialogProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [slugEdited, setSlugEdited] = useState(false);
  const [description, setDescription] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return undefined;
    setName("");
    setSlug("");
    setSlugEdited(false);
    setDescription("");
    setError(null);
    const t = setTimeout(() => nameRef.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [open]);

  const cleanName = name.trim();
  const cleanSlug = toSpaceSlug(slug).replace(/-+$/, "");
  const canCreate = cleanName.length > 0 && cleanName.length <= 80 && !saving;

  const submit = async () => {
    if (!canCreate) return;
    setSaving(true);
    setError(null);
    try {
      const created = await store.getState().createSpace({
        name: cleanName,
        ...(cleanSlug ? { slug: cleanSlug } : {}),
        ...(description.trim() ? { description: description.trim().slice(0, 500) } : {}),
      });
      pushToast({ tone: "success", title: "Space created", description: created.name });
      onOpenChange(false);
      onCreated?.(created.id);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create space.");
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="sm"
      title="Create a space"
      description="Spaces isolate channels, tasks, agents, and connections into one focused workspace."
      data-testid="create-space-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={saving}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="create-space-confirm"
            disabled={!canCreate}
            loading={saving}
            onClick={() => fireAndForget(submit())}
          >
            Create space
          </Button>
        </>
      }
    >
      <DialogBody>
        <Input
          ref={nameRef}
          label="Name"
          aria-label="Space name"
          placeholder="e.g. Engineering"
          maxLength={80}
          value={name}
          onChange={(e) => {
            const val = e.target.value;
            setName(val);
            if (!slugEdited) setSlug(toSpaceSlug(val));
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") fireAndForget(submit());
          }}
          error={error ?? undefined}
        />
        <Input
          label="Short name (optional)"
          aria-label="Space slug"
          placeholder="e.g. engineering"
          value={slug}
          onChange={(e) => {
            setSlugEdited(true);
            setSlug(toSpaceSlug(e.target.value));
          }}
        />
        <Textarea
          label="Description (optional)"
          aria-label="Space description"
          placeholder="What belongs in this space…"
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
