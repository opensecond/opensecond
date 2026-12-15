import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { formatMachineLastSeen, isHomeMachine, isLoopbackServerUrl, linkLocalHutToAccount, otherHomes } from "@/api/account.ts";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { Badge, Button, Icon } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, AccountLinkedMachine } from "@/shared/ipc.ts";

/** A Home and the Devices that joined it. */
export interface HomeGroup {
  home: AccountLinkedMachine;
  devices: AccountLinkedMachine[];
}

/** The account's computers as Homes, each with its Devices; Devices whose Home is gone come last on their own. */
export function groupByHome(machines: readonly AccountLinkedMachine[]): { homes: HomeGroup[]; loose: AccountLinkedMachine[] } {
  const homes: HomeGroup[] = machines.filter(isHomeMachine).map((home) => ({ home, devices: [] }));
  const loose: AccountLinkedMachine[] = [];
  for (const machine of machines) {
    if (isHomeMachine(machine)) continue;
    const group = homes.find((g) => g.home.id === machine.homeMachineId);
    if (group) group.devices.push(machine);
    else loose.push(machine);
  }
  return { homes, loose };
}

const muted = "text-caption text-[var(--eh-text-muted)]";

/** The account's computers, each Home followed by the Devices that joined it. */
export function ComputerList({
  machines,
  onOpen,
  openingId = null,
  onUnlink,
  homeLabel = "Home",
}: {
  machines: readonly AccountLinkedMachine[];
  /** The badge on a computer that keeps the chats; onboarding calls it a Server. */
  homeLabel?: string;
  /** Opens a Home (a Device runs work for its Home and is opened through it, so it has no Open). */
  onOpen?: (machine: AccountLinkedMachine) => void;
  /** The Home being opened, shown loading. */
  openingId?: string | null;
  onUnlink?: (machine: AccountLinkedMachine) => void;
}) {
  const [asking, setAsking] = useState<string | null>(null);
  const { homes, loose } = groupByHome(machines);
  const rows = [...homes.flatMap((g) => [g.home, ...g.devices]), ...loose];
  return (
    <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
      {rows.map((m) => {
        const home = isHomeMachine(m);
        const joined = home ? undefined : machines.find((h) => h.id === m.homeMachineId)?.name;
        return (
          <div key={m.id} data-testid={`account-computer-${m.id}`} className={`flex items-center gap-2.5 py-2 ${home ? "" : "pl-6"}`}>
            <span
              aria-hidden="true"
              className={`h-2 w-2 rounded-full ${m.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]"}`}
            />
            <Icon name={home ? "server" : "laptop"} className="h-4 w-4 text-[var(--eh-text-muted)]" aria-hidden="true" />
            <div className="flex-1 text-list">
              {m.name}
              <div className={muted}>
                {joined && `Joined ${joined} · `}
                {m.connected ? "Online" : `Last seen ${formatMachineLastSeen(m.lastSeen)}`}
              </div>
            </div>
            <Badge tone={home ? "accent" : "neutral"}>{home ? homeLabel : "Device"}</Badge>
            {onOpen && home && asking !== m.id && (
              <Button
                size="sm"
                variant="subtle"
                data-testid={`open-home-${m.id}`}
                loading={openingId === m.id}
                disabled={openingId !== null && openingId !== m.id}
                onClick={() => onOpen(m)}
              >
                Open
              </Button>
            )}
            {onUnlink &&
              (asking === m.id ? (
                <>
                  <Button size="sm" variant="ghost" onClick={() => setAsking(null)}>
                    Cancel
                  </Button>
                  <Button
                    size="sm"
                    variant="danger"
                    data-testid={`confirm-unlink-machine-${m.id}`}
                    onClick={() => {
                      setAsking(null);
                      onUnlink(m);
                    }}
                  >
                    Unlink
                  </Button>
                </>
              ) : (
                <Button size="sm" variant="ghost" data-testid={`unlink-machine-${m.id}`} onClick={() => setAsking(m.id)}>
                  Unlink
                </Button>
              ))}
          </div>
        );
      })}
    </div>
  );
}

export interface HomeSetupStepProps {
  auth: AccountAuthState;
  /** The server on this computer, which signs this computer's link. */
  serverUrl: string | null;
  getClient: () => OpenSecondApiClient | null;
}

/**
 * Right after sign-in: with no Home in the account, this computer becomes it; with one, the person picks between joining
 * it as a Device (recommended: one click, no codes) and starting a separate Home.
 */
export function HomeSetupStep({ auth, serverUrl, getClient }: HomeSetupStepProps) {
  const account = auth.activeAccount;
  const [myKey, setMyKey] = useState<string | null>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const autoLinked = useRef(false);
  const clientFor = useCallback(() => (isLoopbackServerUrl(serverUrl) ? getClient() : null), [getClient, serverUrl]);

  // Which computer this is: the key of its link statement, signed on this computer.
  useEffect(() => {
    const client = clientFor();
    if (myKey !== undefined || !account || !client) return;
    client
      .linkStatement({ account: account.accountId, relayDomain: account.relayDomain })
      .then((link) => setMyKey(link.publicKey))
      .catch(() => setMyKey(null));
  }, [account, clientFor, myKey]);

  const machines = auth.machines;
  // Without this computer's server its key can't be known: it is then none of the listed ones.
  const key = clientFor() ? myKey : null;
  const me = key ? machines?.find((m) => m.publicKey === key) : undefined;
  const homes = useMemo(() => otherHomes(machines, key ?? null), [machines, key]);
  const home = homes[0];

  const link = useCallback(
    async (join?: AccountLinkedMachine) => {
      if (!account) return;
      setBusy(true);
      setError(null);
      try {
        await linkLocalHutToAccount(clientFor(), serverUrl, account, join ? { joinHome: join } : {});
        const joined = join ? await getDesktopBridge().account.joinHome?.(join.id) : null;
        if (joined?.status === "failed") setError(joined.message);
        else setDone(joined?.message ?? (join ? `This computer is a Device of ${join.name}` : "This computer is your Home"));
      } catch (err) {
        setError(String((err as Error).message ?? err));
      } finally {
        setBusy(false);
      }
    },
    [account, clientFor, serverUrl],
  );

  // No Home in the account yet: this computer is it.
  useEffect(() => {
    if (autoLinked.current || !machines || !key || me || homes.length) return;
    autoLinked.current = true;
    link().catch(() => undefined);
  }, [homes.length, key, link, machines, me]);

  const settled = done ?? (me ? (isHomeMachine(me) ? "This computer is your Home" : "This computer is a Device of your Home") : null);
  if (settled) {
    return (
      <div data-testid="home-setup-done" className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
        <Icon name="check-circle" className="h-5 w-5 text-[var(--eh-success)]" aria-hidden="true" />
        {settled}
      </div>
    );
  }
  if (!home || key === undefined) {
    return <div className={muted}>{error ?? "Setting up this computer…"}</div>;
  }
  const choice = (testId: string, icon: "link" | "plus", title: string, text: string, join?: AccountLinkedMachine) => (
    <button
      type="button"
      data-testid={testId}
      disabled={busy}
      onClick={() => {
        link(join).catch(() => undefined);
      }}
      className="flex gap-3 rounded-[12px] border border-[var(--eh-border-subtle)] p-4 text-left hover:border-[var(--eh-accent)]"
    >
      <Icon name={icon} className="h-5 w-5 text-[var(--eh-accent)]" aria-hidden="true" />
      <span>
        <b>{title}</b> {join && <Badge tone="accent">Recommended</Badge>}
        <span className={`block ${muted}`}>{text}</span>
      </span>
    </button>
  );
  return (
    <div data-testid="home-setup-choice" className="flex flex-col gap-3">
      <b>Your account already has a Home</b>
      {choice("home-setup-join", "link", `Join ${home.name} as a Device`, `Chats stay on ${home.name}. No codes.`, home)}
      {choice("home-setup-separate", "plus", "Start a separate Home", "Its own chats; switch from the workspace menu.")}
      {error && (
        <div role="alert" className="text-caption text-[var(--eh-danger)]">
          {error}
        </div>
      )}
    </div>
  );
}
