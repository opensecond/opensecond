import { useEffect, useMemo, useState } from "react";
import type { ModelSelection } from "@/api/types.ts";
import { Card, CardBody, Select, useToast } from "@/design-system/index.ts";
import { loadPicker, saveDefaultChat, usePicker } from "@/features/providers/pickerStore.ts";
import { defaultChatChoices } from "@/features/providers/providerModel.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

/** The main room's id: every room's picker lists the same accounts and models. */
const MAIN_ROOM = 1;

/** Settings › Your ember's model: the model every room answers with unless it has one of its own (`defaultChat`). */
export default function EmberModelCard() {
  const { pushToast } = useToast();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const src = useMemo(() => ({ client, preview }), [client, preview]);
  const picker = usePicker(src, MAIN_ROOM);
  const [current, setCurrent] = useState<ModelSelection | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    loadPicker(src, MAIN_ROOM);
    if (preview || !client) return undefined;
    const ctrl = new AbortController();
    client
      .getProviderPreferences(ctrl.signal)
      .then((prefs) => setCurrent(prefs.defaultChat ?? null))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, preview, src]);

  const choices = defaultChatChoices(picker);
  const at = current ? choices.findIndex((c) => c.key.instanceId === current.instanceId && c.key.model === current.model) : -1;
  const options = [
    { value: "", label: "The server's first model" },
    ...choices.map((c, i) => ({ value: String(i), label: c.label })),
    ...(current && at < 0 ? [{ value: "current", label: `${current.model} (not available now)` }] : []),
  ];

  const change = async (value: string) => {
    if (value === "current") return;
    const picked = value === "" ? null : choices[Number(value)];
    const selection: ModelSelection | null = picked ? { ...picked.key, options: [] } : null;
    setSaving(true);
    try {
      const saved = await saveDefaultChat(src, selection);
      setCurrent(saved ? (saved.defaultChat ?? null) : selection);
      pushToast({
        title: picked ? `Rooms now answer with ${picked.label}` : "Rooms now answer with the server's first model",
        tone: "success",
      });
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Couldn't change the model", tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card>
      <CardBody className="flex flex-col gap-2.5 py-3.5" data-testid="settings-ember-model">
        <div>
          <div className="text-list font-semibold text-[var(--eh-text)]">Your ember&apos;s model</div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            What every room answers with, unless the room has its own: pick a room&apos;s own from the model chip in its header.
          </p>
        </div>
        <div className="max-w-[360px]">
          <Select
            label="Model for every room"
            disabled={saving || picker === undefined}
            value={current ? (at >= 0 ? String(at) : "current") : ""}
            onChange={(value) => {
              change(value).catch(() => undefined);
            }}
            options={options}
          />
        </div>
      </CardBody>
    </Card>
  );
}
