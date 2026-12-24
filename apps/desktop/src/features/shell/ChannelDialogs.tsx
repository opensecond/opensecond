import { useEffect, useMemo, useRef, useState } from "react";
import type { AgentMode, ChannelVisibility, RosterAgent, ScopeRole } from "@/api/types.ts";
import { Button, Checkbox, Dialog, DialogBody, Icon, Input, SegmentedControl, Select } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AGENT_MODE_LABEL, AGENT_MODE_LINE, channelIcon, isBoundedScope, spaceAgents, toChannelName } from "./channels.ts";
import { MAIN_AGENT_ID, listSidebarRooms } from "./sidebarRooms.ts";
import { useScopeActions } from "./useScopeActions.ts";

const MODE_OPTIONS = (["active", "listen", "mention"] as const).map((m) => ({ value: m, label: AGENT_MODE_LABEL[m] }));

/** `+` on Channels: a name, `#` public or `🔒` private (private in the Personal Space), and the Agents to add with a mode each. */
export function CreateChannelDialog({
  open,
  onOpenChange,
  spaceId: propSpaceId,
  spaceName,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  spaceId?: number;
  spaceName?: string;
}) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const storeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const targetSpaceId = propSpaceId ?? storeSpaceId;
  const actions = useScopeActions();
  const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const agents = useMemo(() => {
    const all = spaceAgents(state, mainRoom);
    return all.filter((a) => {
      if (a.id === MAIN_AGENT_ID) return true;
      const home = a.homeSpace ?? 1;
      if (home !== targetSpaceId) return false;
      if (targetSpaceId === 1 && a.principalKind === "external_principal") return false;
      return true;
    });
  }, [state, mainRoom, targetSpaceId]);

  const [name, setName] = useState("");
  const [visibility, setVisibility] = useState<ChannelVisibility>("private");
  const [picked, setPicked] = useState<Record<string, AgentMode>>({ [MAIN_AGENT_ID]: "active" });
  const [saving, setSaving] = useState(false);

  const nameRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (!open) return undefined;
    setName("");
    setVisibility("private");
    setPicked({ [MAIN_AGENT_ID]: "active" });
    // The dialog focuses its first control (Close) as it opens; the name is what you type first.
    const t = setTimeout(() => nameRef.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [open]);

  const clean = toChannelName(name).replace(/-+$/, "");
  const taken = (state?.rooms ?? []).some((r) => r.name.toLowerCase() === clean);
  const canMake = clean.length > 0 && !taken && !saving;

  const make = async () => {
    if (!canMake) return;
    setSaving(true);
    const roster: RosterAgent[] = Object.entries(picked).map(([agent, mode]) => ({ agent, mode }));
    const view = await actions.createChannel({
      name: clean,
      visibility,
      agents: roster,
      ...(targetSpaceId > 1 ? { spaceId: targetSpaceId } : {}),
    });
    setSaving(false);
    if (view) {
      onOpenChange(false);
      store.getState().selectRoom(view.room);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="sm"
      title="Create a channel"
      description={
        targetSpaceId > 1 && spaceName
          ? `In ${spaceName}. Channels are where a topic lives: you and the Agents you add.`
          : "Channels are where a topic lives: you and the Agents you add."
      }
      data-testid="create-channel-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="create-channel-confirm"
            disabled={!canMake}
            loading={saving}
            onClick={() => fireAndForget(make())}
          >
            Create
          </Button>
        </>
      }
    >
      <DialogBody>
        <Input
          label="Name"
          ref={nameRef}
          aria-label="Channel name"
          placeholder="e.g. release-plan"
          value={name}
          onChange={(e) => setName(toChannelName(e.target.value))}
          leading={<Icon name={channelIcon({ visibility })} className="h-3.5 w-3.5" />}
          error={taken ? "A channel already has that name." : undefined}
          onKeyDown={(e) => {
            if (e.key === "Enter") fireAndForget(make());
          }}
        />
        <SegmentedControl
          aria-label="Visibility"
          fullWidth
          size="sm"
          value={visibility}
          onChange={setVisibility}
          options={[
            { value: "public", label: "Public", icon: <Icon name="hash" className="h-3.5 w-3.5" /> },
            { value: "private", label: "Private", icon: <Icon name="lock" className="h-3.5 w-3.5" /> },
          ]}
        />
        <p className="text-caption text-[var(--eh-text-muted)]">
          {visibility === "public" ? "Everyone in this Space can see and join it." : "Only its members know it exists."}
        </p>
        <div className="flex flex-col gap-1">
          <span className="text-caption font-medium text-[var(--eh-text-muted)]">Agents</span>
          {agents.map((agent) => {
            const mode = picked[agent.id];
            return (
              <div key={agent.id} data-testid={`create-channel-agent-${agent.id}`} className="flex min-h-[34px] items-center gap-2">
                <Checkbox
                  checked={mode !== undefined}
                  aria-label={`Add ${agent.name}`}
                  label={agent.name}
                  description={mode !== undefined ? AGENT_MODE_LINE[mode] : undefined}
                  onCheckedChange={(on) =>
                    setPicked((cur) => {
                      const next = { ...cur };
                      if (on) next[agent.id] = "active";
                      else delete next[agent.id];
                      return next;
                    })
                  }
                  className="min-w-0 flex-1"
                />
                {mode !== undefined && (
                  <SegmentedControl
                    aria-label={`${agent.name} mode`}
                    size="sm"
                    value={mode}
                    onChange={(m) => setPicked((cur) => ({ ...cur, [agent.id]: m }))}
                    options={MODE_OPTIONS.map((o) => ({ ...o, label: o.value === "mention" ? "Mention" : o.label }))}
                  />
                )}
              </div>
            );
          })}
        </div>
      </DialogBody>
    </Dialog>
  );
}

/**
 * `+ Add external people`: choose the Thread, Task or Channel (the open one first), who (a name and an address), and as what:
 * a guest in one Thread or Task, or a member of a Channel.
 */
export function AddExternalPeopleDialog({
  open,
  onOpenChange,
  roomId,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  roomId?: number | null;
}) {
  const state = useWorkspace((s) => s.state);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const actions = useScopeActions();
  const rooms = useMemo(() => {
    const all = (state?.rooms ?? []).filter((r) => r.status !== "archived");
    const first = roomId ?? activeRoom;
    return [...all.filter((r) => r.id === first), ...all.filter((r) => r.id !== first)];
  }, [activeRoom, roomId, state?.rooms]);

  const [target, setTarget] = useState("");
  const [address, setAddress] = useState("");
  const [name, setName] = useState("");
  const [saving, setSaving] = useState(false);

  const addressRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (!open) return undefined;
    setTarget(String(rooms[0]?.id ?? ""));
    setAddress("");
    setName("");
    const t = setTimeout(() => addressRef.current?.focus(), 30);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reset only when it opens
  }, [open]);

  const room = rooms.find((r) => String(r.id) === target);
  const role: ScopeRole = room && !isBoundedScope(room) ? "member" : "thread_guest";
  const canAdd = Boolean(room) && address.trim().length > 2 && !saving;

  const add = async () => {
    if (!room || !canAdd) return;
    setSaving(true);
    const view = await actions.addExternal(room.id, { address: address.trim(), ...(name.trim() ? { name: name.trim() } : {}), role });
    setSaving(false);
    if (view) onOpenChange(false);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="sm"
      title="Add external people"
      description="Someone from outside this Space sees only the conversation you let them into."
      data-testid="add-external-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="add-external-confirm"
            disabled={!canAdd}
            loading={saving}
            iconLeft={<Icon name="user-plus" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => fireAndForget(add())}
          >
            Add
          </Button>
        </>
      }
    >
      <DialogBody>
        <Select
          label="Where"
          value={target}
          onChange={setTarget}
          options={rooms.map((r) => ({
            value: String(r.id),
            label: `${isBoundedScope(r) ? "↳ " : channelIcon(r) === "hash" ? "# " : "🔒 "}${r.name}`,
          }))}
        />
        <Input
          ref={addressRef}
          label="Email or handle"
          aria-label="Email or handle"
          placeholder="name@example.com"
          value={address}
          onChange={(e) => setAddress(e.target.value)}
        />
        <Input label="Name (optional)" aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
        <p className="text-caption text-[var(--eh-text-muted)]">
          {role === "member" ? "They join this channel as a member." : "They join this one thread as a guest, and see nothing above it."}
        </p>
      </DialogBody>
    </Dialog>
  );
}

/** Confirmation dialog before permanently deleting a channel and its messages. */
export function DeleteChannelDialog({
  open,
  onOpenChange,
  room,
  onDeleted,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  room: { id: number; name: string } | null;
  onDeleted?: () => void;
}) {
  const actions = useScopeActions();
  const [deleting, setDeleting] = useState(false);

  const confirm = async () => {
    if (!room || deleting) return;
    setDeleting(true);
    const ok = await actions.deleteChannel(room.id);
    setDeleting(false);
    if (ok) {
      onOpenChange(false);
      onDeleted?.();
    }
  };

  return (
    <Dialog
      open={open && room !== null}
      onOpenChange={onOpenChange}
      size="sm"
      title={room ? `Delete #${room.name}?` : "Delete channel?"}
      description="This permanently deletes the channel and all of its messages. Threads created here will be kept, and this cannot be undone."
      data-testid="delete-channel-dialog"
      footer={
        <>
          <Button variant="ghost" disabled={deleting} onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            variant="danger"
            data-testid="delete-channel-confirm"
            loading={deleting}
            iconLeft={<Icon name="trash" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => fireAndForget(confirm())}
          >
            Delete channel
          </Button>
        </>
      }
    >
      <DialogBody>
        <p className="text-caption text-[var(--eh-text-muted)]">
          Messages, pins, and child threads inside this channel will be removed from this workspace immediately.
        </p>
      </DialogBody>
    </Dialog>
  );
}
