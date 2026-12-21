import { Suspense, lazy, useEffect, useMemo, useState } from "react";
import type { ProvisionProvider, ProvisionProviderCatalog } from "@/api/types.ts";
import { Icon, cn, type IconName } from "@/design-system/index.ts";
import { WarmButton, WarmCheck, WarmDot, WarmLabel, WarmProgress } from "@/design-system/warm/Warm.tsx";
import { StepBars } from "@/features/connections/connect/connectParts.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import {
  DEMO_HOME_COMPUTER,
  DEMO_MOVE,
  DEMO_MOVE_PROGRESS,
  DEMO_REGIONS,
  DEMO_RENT_ACCOUNT,
  DEMO_TIERS,
  MOVE_STEPS,
  type MoveStep,
  type ServerTier,
} from "./whereDemo.ts";
import "./where.css";

const CloudProvisionerDialog = lazy(() =>
  import("@/features/huts/CloudProvisionerDialog.tsx").then((m) => ({ default: m.CloudProvisionerDialog })),
);
const MoveServerDialog = lazy(() => import("@/features/huts/MoveServerDialog.tsx").then((m) => ({ default: m.MoveServerDialog })));

export type WhereChoice = "this" | "cloud" | "own";
type RentProvider = Exclude<ProvisionProvider, "generic_linux">;

const RENT_PROVIDERS: readonly { id: RentProvider; name: string }[] = [
  { id: "digital_ocean", name: "DigitalOcean" },
  { id: "hetzner", name: "Hetzner" },
];

interface PlaceCard {
  id: WhereChoice;
  icon: IconName;
  title: string;
  detail: string;
  alwaysOn: string;
  cost: string;
  tag?: string;
}

function tiersOf(catalog: ProvisionProviderCatalog | undefined): ServerTier[] {
  return (catalog?.sizes ?? [])
    .filter((s) => s.available)
    .map((s) => ({
      id: s.id,
      name: s.name.replace(/\s*\(.*\)\s*$/, "") || s.id,
      spec: `${s.vcpus} CPU · ${Math.round(s.memoryMb / 1024)} GB · ${s.diskGb} GB disk`,
    }));
}

/**
 * Settings › Where it lives (W8.4): the machine that runs your teammates and keeps your memory. This computer (free,
 * only while awake), OpenSecond Cloud (always on, a monthly plan), or a server of your own you rent or bring. Renting
 * opens the guided server setup; the move brings chats, memory, connections, keys and teammates over.
 */
export function WhereItLivesPane() {
  const store = useWorkspaceStoreApi();
  const demo = useWarmDemo();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());

  const [choice, setChoice] = useState<WhereChoice>(demo ? "own" : "this");
  const [provider, setProvider] = useState<RentProvider>("digital_ocean");
  const [catalog, setCatalog] = useState<ProvisionProviderCatalog[]>([]);
  const [tier, setTier] = useState<string>(demo ? "standard" : "");
  const [region, setRegion] = useState<string>(demo ? "tor" : "");
  const [provisionOpen, setProvisionOpen] = useState(false);
  const [moveOpen, setMoveOpen] = useState(false);

  useEffect(() => {
    if (demo || isPreview || !client) return undefined;
    const ctl = new AbortController();
    client
      .getProvisionProviders(ctl.signal)
      .then((res) => setCatalog(Array.isArray(res?.providers) ? res.providers : []))
      .catch(() => undefined);
    return () => ctl.abort();
  }, [client, demo, isPreview]);

  const computer = demo ? DEMO_HOME_COMPUTER : "This computer";
  const providerName = RENT_PROVIDERS.find((p) => p.id === provider)?.name ?? "the provider";
  const liveCatalog = catalog.find((c) => c.provider === provider);
  const tiers = useMemo<readonly ServerTier[]>(
    () => (demo ? (provider === "digital_ocean" ? DEMO_TIERS : DEMO_TIERS.map((t) => ({ ...t, price: undefined }))) : tiersOf(liveCatalog)),
    [demo, liveCatalog, provider],
  );
  const regions = demo ? DEMO_REGIONS : (liveCatalog?.regions ?? []).filter((r) => r.available).map((r) => ({ id: r.id, name: r.name }));
  const pickedTier = tier || tiers.find((t) => t.recommended)?.id || tiers[0]?.id || "";
  const pickedRegion = region || regions[0]?.id || "";

  const places: readonly PlaceCard[] = [
    {
      id: "this",
      icon: "monitor",
      title: "This computer",
      detail: demo ? `${DEMO_HOME_COMPUTER}. Where it lives now.` : "The computer you're on. Online while it is awake.",
      alwaysOn: "Only while awake",
      cost: "Free",
    },
    {
      id: "cloud",
      icon: "cloud",
      title: "OpenSecond Cloud",
      detail: "Your own sealed machine, run by us. Easiest way to be always on.",
      alwaysOn: "Yes",
      cost: "Monthly plan",
    },
    {
      id: "own",
      icon: "server",
      title: "Your own server",
      detail: "Rent one from DigitalOcean or Hetzner, or use a Linux box at home.",
      alwaysOn: "Yes",
      cost: demo ? "From $6/mo" : "Yours to pick",
      tag: "Rent or bring",
    },
  ];

  const step =
    choice === "this"
      ? { n: 1, caption: "Choose" }
      : choice === "cloud"
        ? { n: 2, caption: "Set up the Cloud" }
        : { n: 2, caption: "Rent a server" };
  const moveSteps: readonly MoveStep[] = demo ? DEMO_MOVE : MOVE_STEPS.map((s) => ({ ...s, state: "waiting" as const, detail: "Waiting" }));
  const destination = demo
    ? (regions.find((r) => r.id === pickedRegion)?.name ?? "Toronto")
    : choice === "cloud"
      ? "the Cloud"
      : "your server";

  return (
    <div data-testid="where-it-lives-pane" className="wh-pane">
      <div className="flex items-end gap-3.5">
        <div className="min-w-0 flex-1">
          <h1 className="cn-title">Where should OpenSecond live?</h1>
          <p className="wk-mt mt-1 text-tab">
            The machine that runs your teammates, keeps your memory and does the work. Your phone and other computers connect to it.
          </p>
        </div>
        <StepBars step={step.n} of={4} caption={step.caption} width={240} />
      </div>

      <div role="radiogroup" aria-label="Where should OpenSecond live?" className="grid grid-cols-3 gap-3.5">
        {places.map((p) => (
          <button
            key={p.id}
            type="button"
            role="radio"
            aria-checked={choice === p.id}
            data-testid={`where-${p.id}`}
            className="wk-opt wh-place"
            onClick={() => setChoice(p.id)}
          >
            <span className="flex w-full items-center gap-[9px]">
              <Icon name={p.icon} aria-hidden="true" className="h-[18px] w-[18px]" />
              <b className="flex-1">{p.title}</b>
              {p.tag && <span className="cn-pill">{p.tag}</span>}
              <span aria-hidden="true" className={choice === p.id ? "wk-radio on" : "wk-radio"} />
            </span>
            <span className="wh-place-detail">{p.detail}</span>
            <span className="mt-auto w-full">
              <span className="wh-kv">
                <span className="wk-mt">Always on</span>
                <b>{p.alwaysOn}</b>
              </span>
              <span className="wh-kv">
                <span className="wk-mt">Cost</span>
                <b>{p.cost}</b>
              </span>
            </span>
          </button>
        ))}
      </div>

      <div className="wh-split">
        {choice === "own" && (
          <section aria-label="Rent a server" className="wk-card cn-col px-5 py-4">
            <div className="mb-2.5 flex items-center gap-2.5">
              <b className="flex-1 text-body-lg">Rent a server</b>
              {demo && (
                <span className="wk-xs wk-mt flex items-center gap-1.5" data-testid="where-rent-account">
                  <WarmDot tone="ok" />
                  Signed in as {DEMO_RENT_ACCOUNT}
                </span>
              )}
            </div>
            <div role="radiogroup" aria-label="Who rents it" className="wh-prov">
              {RENT_PROVIDERS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  role="radio"
                  aria-checked={provider === p.id}
                  data-testid={`where-provider-${p.id}`}
                  onClick={() => {
                    setProvider(p.id);
                    if (!demo) {
                      setTier("");
                      setRegion("");
                    }
                  }}
                >
                  <Icon name={p.id === "digital_ocean" ? "cloud" : "server"} aria-hidden="true" className="h-[15px] w-[15px]" />
                  {p.name}
                </button>
              ))}
            </div>

            {tiers.length > 0 ? (
              <div role="radiogroup" aria-label="Server size" className="mt-3 grid gap-[7px]">
                {tiers.map((t) => (
                  <button
                    key={t.id}
                    type="button"
                    role="radio"
                    aria-checked={pickedTier === t.id}
                    data-testid={`where-tier-${t.id}`}
                    className="wk-opt wh-tier"
                    onClick={() => setTier(t.id)}
                  >
                    <span aria-hidden="true" className={pickedTier === t.id ? "wk-radio on" : "wk-radio"} />
                    <span className="min-w-0 flex-1">
                      <b>
                        {t.name}
                        {t.recommended && <span className="cn-pill sun">Recommended</span>}
                      </b>
                      <span className="wh-tier-spec">{t.spec}</span>
                    </span>
                    {t.price && <b>{t.price}</b>}
                  </button>
                ))}
              </div>
            ) : (
              <p className="cn-box mt-3" data-testid="where-no-sizes">
                Sizes and regions show here once {providerName} is reachable. The guided setup asks for its key first.
              </p>
            )}

            {regions.length > 0 && (
              <div className="mt-3 flex flex-wrap items-center gap-[7px]">
                <WarmLabel as="p" className="mr-1">
                  Region
                </WarmLabel>
                <div role="radiogroup" aria-label="Region" className="flex flex-wrap gap-[7px]">
                  {regions.map((r) => (
                    <button
                      key={r.id}
                      type="button"
                      role="radio"
                      aria-checked={pickedRegion === r.id}
                      data-testid={`where-region-${r.id}`}
                      className="wk-chip !h-[30px]"
                      onClick={() => setRegion(r.id)}
                    >
                      {r.name}
                    </button>
                  ))}
                </div>
              </div>
            )}

            <div className="mt-auto flex items-center gap-2.5 pt-3">
              <span className="wk-xs wk-mt flex-1">
                {demo && provider === "digital_ocean"
                  ? "Billed by DigitalOcean · $14.40/mo with backups. The server is yours."
                  : `Billed by ${providerName}. The server is yours.`}
              </span>
              <WarmButton tone="sun" size="lg" data-testid="where-create-server" onClick={() => setProvisionOpen(true)}>
                Create my server
              </WarmButton>
            </div>
          </section>
        )}

        {choice === "this" && (
          <section aria-label="Stay on this computer" className="wk-card cn-col px-5 py-4">
            <b className="text-body-lg">Staying on {demo ? DEMO_HOME_COMPUTER : "this computer"}</b>
            <p className="wk-meta wk-mt mt-1">Works while this computer is awake. Your chats and memory stay here.</p>
            <p className="cn-box mt-3">Coming from another OpenSecond? Bring its chats, memory and teammates here in one go.</p>
            <div className="mt-auto flex justify-end pt-3">
              <WarmButton data-testid="where-move-here" onClick={() => setMoveOpen(true)}>
                Move from another server
              </WarmButton>
            </div>
          </section>
        )}

        {choice === "cloud" && (
          <section aria-label="OpenSecond Cloud" className="wk-card cn-col px-5 py-4">
            <b className="text-body-lg">OpenSecond Cloud</b>
            <p className="wk-meta wk-mt mt-1">
              Always on, run by us. You set it up once and everything moves over; nothing is deleted here.
            </p>
            <div className="mt-auto flex justify-end pt-3">
              <WarmButton
                tone="sun"
                size="lg"
                data-testid="where-set-up-cloud"
                onClick={() => store.getState().navigate({ kind: "settings", pane: "devices" })}
              >
                Set up the Cloud
              </WarmButton>
            </div>
          </section>
        )}

        <section aria-label="Moving in" className="wk-card cn-col px-5 py-4" data-testid="where-moving-in">
          <div className="flex items-center gap-2.5">
            <b className="flex-1 text-body-lg">Moving in…</b>
            <span className="cn-pill">Preview of the next step</span>
          </div>
          <div className="mt-3 mb-1.5 flex items-center gap-2.5 text-meta font-semibold">
            <span>{computer}</span>
            <span className="flex-1">
              <WarmProgress value={demo ? DEMO_MOVE_PROGRESS : 0} label={`Moving to ${destination}`} />
            </span>
            <span>{destination}</span>
          </div>
          {moveSteps.map((s) => (
            <div key={s.id} className="cn-row" data-testid={`where-move-${s.id}`}>
              {s.state === "done" ? (
                <WarmCheck checked label={s.label} />
              ) : s.state === "doing" ? (
                <Icon name="loader" aria-label={`${s.label}: moving`} className="h-[18px] w-[18px] animate-spin" />
              ) : (
                <span aria-hidden="true" className="wk-radio wh-dashed" />
              )}
              <div>
                <b className={cn(s.state === "waiting" && "!font-medium text-[var(--eh-text-muted)]")}>{s.label}</b>
              </div>
              {s.detail && <span className="wk-xs wk-mt">{s.detail}</span>}
            </div>
          ))}
          <p className="cn-box mt-auto flex gap-2">
            <Icon name="clock" aria-hidden="true" className="mt-px h-3.5 w-3.5 shrink-0" />
            <span>
              {demo ? "About 2 minutes left. " : ""}Tasks pause, then pick up where they stopped. Nothing is deleted here until the move is
              done.
            </span>
          </p>
        </section>
      </div>

      {provisionOpen && (
        <Suspense fallback={null}>
          <CloudProvisionerDialog open={provisionOpen} onOpenChange={setProvisionOpen} />
        </Suspense>
      )}
      {moveOpen && (
        <Suspense fallback={null}>
          <MoveServerDialog open={moveOpen} onOpenChange={setMoveOpen} initialMode="migrate" />
        </Suspense>
      )}
    </div>
  );
}
