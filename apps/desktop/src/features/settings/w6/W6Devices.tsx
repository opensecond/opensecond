import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import type { ChromeProfile, Machine, MachinesPage, RunnerRow } from "@/api/types.ts";
import { Icon, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmKv } from "@/design-system/warm/Warm.tsx";
import { AddHutDialog } from "@/features/huts/AddHutDialog.tsx";
import { PREVIEW_MACHINES, PREVIEW_RUNNERS } from "@/features/phase4PreviewData.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { formatHutHost, resolveHomeDeviceId } from "../hutRole.ts";
import { QrMatrixSvg } from "../QrMatrixSvg.tsx";
import { W6Section, W6Status, W6Tile } from "./W6Parts.tsx";
import type { W6Device, W6Devices } from "./w6Model.ts";

const LazyMoveServerDialog = lazy(() => import("@/features/huts/MoveServerDialog.tsx").then((m) => ({ default: m.MoveServerDialog })));

const STATUS_WORDS = { running: "Running", online: "Online", offline: "Offline" } as const;

function seenLabel(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (!Number.isFinite(at.getTime())) return null;
  const mins = Math.round((Date.now() - at.getTime()) / 60_000);
  if (mins < 2) return "Now";
  if (mins < 60) return `${mins} min ago`;
  return `${at.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" })} · ${at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}`;
}

const platformIcon = (platform?: string | null): W6Device["icon"] => (/mac|darwin/i.test(platform ?? "") ? "monitor" : "laptop");

/** The devices the server knows: the home it runs on, the computers joined to it, and the Chrome extension. */
export function devicesFromServer(input: {
  machines: readonly Machine[];
  runners: readonly RunnerRow[];
  chrome: readonly ChromeProfile[];
  homeUrl: string | null;
  running: boolean;
}): W6Devices {
  const homeId = resolveHomeDeviceId(input.machines, input.runners, input.homeUrl ?? undefined);
  const home = input.machines.find((m) => m.id === homeId);
  const homeName = home?.name ?? "this computer";
  const devices: W6Device[] = input.machines.map((m) => {
    const isHome = m.id === homeId;
    const offline = m.state === "offline" || m.state === "stale";
    const jobs = (m.sessions ?? []).filter((s) => s.running).length;
    const facts = [
      ...(isHome ? [{ k: "Running jobs", v: String(jobs) }] : []),
      ...(m.platform ? [{ k: "System", v: m.platform }] : []),
      ...(offline || !isHome ? [{ k: "Last seen", v: seenLabel(m.seen) ?? "—" }] : []),
    ];
    return {
      id: m.id,
      icon: platformIcon(m.platform),
      name: m.name,
      detail: isHome ? "Server · you are here" : `Connected to ${homeName}`,
      status: offline ? "offline" : isHome ? "running" : "online",
      facts,
    };
  });
  if (input.chrome.length > 0) {
    const last = [...input.chrome]
      .map((c) => c.seen)
      .filter(Boolean)
      .sort()
      .pop();
    devices.push({
      id: "chrome",
      icon: "chrome",
      name: "Chrome extension",
      detail: "Lets your teammates use your browser",
      status: input.chrome.some((c) => c.connected) ? "online" : "offline",
      facts: [
        { k: "Profiles", v: input.chrome.map((c) => c.label || c.name).join(", ") },
        ...(last ? [{ k: "Last used", v: seenLabel(last) ?? "—" }] : []),
      ],
    });
  }
  return {
    home: {
      name: homeName,
      detail: `Works while ${home ? "it" : "this computer"} is awake · your chats and memory stay here`,
      running: input.running,
    },
    devices,
    pairing: { code: null, address: input.homeUrl ? formatHutHost(input.homeUrl) : null },
  };
}

/** The live devices, refreshed while the page is open. */
export function useLiveDevices(): { model: W6Devices; reload: () => void } {
  const store = useWorkspaceStoreApi();
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const mode = useWorkspace((s) => s.connectionMode);
  const chrome = useWorkspace((s) => s.state?.chrome);
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const homeUrl = useWorkspace((s) => s.activeUrl ?? s.primaryUrl ?? null);
  const [page, setPage] = useState<MachinesPage | null>(() => (preview ? PREVIEW_MACHINES : null));
  const [runners, setRunners] = useState<readonly RunnerRow[]>(() => (preview ? PREVIEW_RUNNERS : []));

  const load = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || preview) return;
    const [m, r] = await Promise.allSettled([client.listMachines(), client.listRunners()]);
    if (m.status === "fulfilled") setPage(m.value);
    if (r.status === "fulfilled" && Array.isArray(r.value?.runners)) setRunners(r.value.runners);
  }, [preview, store]);

  useEffect(() => {
    load().catch(() => undefined);
    if (preview) return undefined;
    const id = setInterval(() => {
      load().catch(() => undefined);
    }, 15_000);
    return () => clearInterval(id);
  }, [load, preview]);

  const model = useMemo(
    () =>
      devicesFromServer({
        machines: Array.isArray(page?.machines) ? page.machines : [],
        runners,
        chrome: Array.isArray(chrome) ? chrome : [],
        homeUrl: homeUrl ?? hutStatus?.url ?? null,
        running: Boolean(hutStatus?.running) || mode === "live" || mode === "preview",
      }),
    [chrome, homeUrl, hutStatus, mode, page?.machines, runners],
  );
  return { model, reload: () => void load().catch(() => undefined) };
}

function DeviceCard({ device, onRemind }: { device: W6Device; onRemind?: () => void }) {
  return (
    <div className="wk-card w6-dev" data-testid={`w6-device-${device.id}`}>
      <div className="w6-dev-h">
        {device.icon === "chrome" ? <W6Tile logo="chrome" size={40} radius={12} /> : <W6Tile icon={device.icon} size={40} radius={12} />}
        <div className="min-w-0 flex-1">
          <b>{device.name}</b>
          <p>{device.detail}</p>
        </div>
        <W6Status tone={device.status === "offline" ? "quiet" : "ok"}>{STATUS_WORDS[device.status]}</W6Status>
      </div>
      {device.facts.map((f) => (
        <WarmKv key={f.k} k={f.k} v={f.v} />
      ))}
      {device.offlineActions && (
        <div className="mt-2.5 flex gap-2">
          <WarmButton size="sm" onClick={onRemind}>
            Remind me to open it
          </WarmButton>
          <WarmButton size="sm" tone="quiet">
            Remove
          </WarmButton>
        </div>
      )}
    </div>
  );
}

/** W6.2 Devices & servers: where OpenSecond lives, every device joined to it, and pairing one more. */
export function W6DevicesView({
  model,
  onMintPairCode,
  onChanged,
}: {
  model: W6Devices;
  /** Shows a fresh pairing code; left out where the code is already drawn. */
  onMintPairCode?: () => Promise<string>;
  onChanged?: () => void;
}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [addOpen, setAddOpen] = useState(false);
  const [moveOpen, setMoveOpen] = useState(false);
  const [code, setCode] = useState<string | null>(model.pairing.code);
  const [minting, setMinting] = useState(false);

  const mint = () => {
    if (!onMintPairCode) return;
    setMinting(true);
    onMintPairCode()
      .then((c) => setCode(c))
      .catch((err: unknown) => pushToast({ title: err instanceof Error ? err.message : "Couldn't make a pairing code", tone: "danger" }))
      .finally(() => setMinting(false));
  };

  return (
    <div data-testid="w6-devices">
      <W6Section
        title="Your devices"
        detail="One home runs OpenSecond. Everything else connects to it."
        action={
          <WarmButton icon={<Icon name="plus" className="h-4 w-4" />} onClick={() => setAddOpen(true)} data-testid="w6-connect-device">
            Connect a device
          </WarmButton>
        }
      >
        <div className="wk-cw mt-1.5 flex items-center gap-3.5 px-[18px] py-3.5" data-testid="w6-home-banner">
          <W6Tile icon="building" size={44} radius={13} />
          <div className="min-w-0 flex-1">
            <b className="text-body-lg">OpenSecond lives on {model.home.name}</b>
            <p className="wk-meta wk-mt">{model.home.detail}</p>
          </div>
          {model.home.running && <W6Status tone="ok">Running</W6Status>}
          <WarmButton size="sm" trail={<Icon name="arrow-right" className="h-3.5 w-3.5" />} onClick={() => setMoveOpen(true)}>
            Move to the cloud
          </WarmButton>
        </div>

        {model.devices.length > 0 && (
          <div className="w6-grid2 mt-3.5">
            {model.devices.map((d) => (
              <DeviceCard
                key={d.id}
                device={d}
                onRemind={() => pushToast({ title: `I'll remind you to open ${d.name}`, tone: "success" })}
              />
            ))}
          </div>
        )}

        <div className="wk-card mt-3.5 flex items-center gap-5 px-[18px] py-3.5" data-testid="w6-pairing">
          {code ? (
            <div className="w6-qr">
              <QrMatrixSvg value={code} sizePx={96} />
            </div>
          ) : (
            <W6Tile icon="smartphone" size={44} radius={13} />
          )}
          <div className="min-w-0 flex-1">
            <b className="text-body-lg">Add your phone or another computer</b>
            <p className="wk-sm wk-mt mt-0.5 max-w-[440px]">
              Open OpenSecond on it and scan this code, or type the pairing code. It only works on your home network for the next 10
              minutes.
            </p>
            <div className="mt-2.5 flex items-center gap-2.5">
              {code ? (
                <span className="w6-code" data-testid="w6-pairing-code">
                  {code}
                </span>
              ) : (
                <WarmButton size="sm" onClick={mint} disabled={!onMintPairCode || minting} data-testid="w6-show-pairing-code">
                  {minting ? "Making a code…" : "Show pairing code"}
                </WarmButton>
              )}
              {model.pairing.address && <span className="wk-meta wk-mt">{model.pairing.address}</span>}
            </div>
          </div>
        </div>
      </W6Section>

      <AddHutDialog open={addOpen} onOpenChange={setAddOpen} onJoined={() => onChanged?.()} />
      {moveOpen && (
        <Suspense fallback={null}>
          <LazyMoveServerDialog
            open={moveOpen}
            onOpenChange={setMoveOpen}
            onCompleted={() => {
              onChanged?.();
              store
                .getState()
                .refreshRoomState()
                .catch(() => undefined);
            }}
          />
        </Suspense>
      )}
    </div>
  );
}
