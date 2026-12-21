import { Suspense, lazy, useEffect, useMemo, useState } from "react";
import type { CatalogEntry, ChromePairing, DiscoveredChromeProfile } from "@/api/types.ts";
import { Icon, InitialsTile, cn, useToast } from "@/design-system/index.ts";
import chromeLogo from "@/design-system/logos/chrome.svg";
import gmailLogo from "@/design-system/logos/gmail.svg";
import { WarmButton, WarmLabel, WarmOption, WarmPage } from "@/design-system/warm/Warm.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import type { DirectoryEntry } from "../directory.ts";
import { DEMO_CHROME_PAIRING, DEMO_CHROME_PROFILES, DEMO_COMPUTER, DEMO_SPACES } from "./connectDemo.ts";
import { BrandTile, ConnectHeader, ConnectNote, SpaceChips, useSpaceChoices } from "./connectParts.tsx";

const ConnectFlowDialog = lazy(() => import("../ConnectFlowDialog.tsx").then((m) => ({ default: m.ConnectFlowDialog })));

export type GmailAccess = "read" | "draft" | "send";
type GmailWay = "quick" | "full";

const ACCESS: readonly { id: GmailAccess; title: string; detail: string }[] = [
  { id: "read", title: "Read only", detail: "Search and read mail. Never writes anything." },
  { id: "draft", title: "Read and draft", detail: "Also writes drafts for you to send. Recommended." },
  { id: "send", title: "Read, draft and send", detail: "Sends only after your yes, every time" },
];

/** The directory's Gmail entry, for the preview's sample connect flow. */
const GMAIL_ENTRY: DirectoryEntry = {
  id: "gmail",
  name: "Gmail",
  detail: "Reads and searches your inbox",
  category: "mail",
  state: "available",
  mark: { logo: gmailLogo },
  action: { kind: "plugin", pluginId: "gmail" },
};

interface ProfileRow {
  key: string;
  label: string;
  detail: string;
  state: "paired" | "pairing" | "unpaired";
  /** The live profile it is, to pair it. */
  live?: DiscoveredChromeProfile;
}

const PROFILE_STATE_WORDS: Record<ProfileRow["state"], string> = {
  paired: "Already paired",
  pairing: "Pairing now",
  unpaired: "Not paired",
};

function pairingFor(row: ProfileRow, pairings: readonly ChromePairing[]): ChromePairing | undefined {
  return pairings.find((p) => !p.paired && (p.label === row.label || p.name === row.label));
}

/**
 * Apps › Connect Gmail & Chrome (W8.2). Gmail: the Space, what OpenSecond may do, and Quick (an app password) or Full
 * (your own Google app); both open the existing connect flow. Chrome: pick a profile on this computer and pair it; the
 * extension shows the same code to check.
 */
export function ConnectGmailChromePage() {
  const store = useWorkspaceStoreApi();
  const demo = useWarmDemo();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const serverUrl = useWorkspace((s) => s.activeUrl ?? s.primaryUrl ?? s.hutStatus?.url ?? null);
  const livePairings = useWorkspace((s) => s.state?.chromePairing);
  const { pushToast } = useToast();
  const liveSpaces = useSpaceChoices();
  const spaces = demo ? DEMO_SPACES : liveSpaces;

  const [spaceId, setSpaceId] = useState<number>(spaces[0]?.id ?? 1);
  const [access, setAccess] = useState<GmailAccess>("draft");
  const [way, setWay] = useState<GmailWay>("quick");
  const [flow, setFlow] = useState<{ entry: DirectoryEntry | null; catalogEntry: CatalogEntry | null } | null>(null);
  const [opening, setOpening] = useState(false);

  // Chrome
  const [discovered, setDiscovered] = useState<DiscoveredChromeProfile[]>([]);
  const [pairings, setPairings] = useState<ChromePairing[]>(() => [...(livePairings ?? [])]);
  const [picked, setPicked] = useState<string | null>(demo ? "2" : null);
  const [pairing, setPairing] = useState(false);
  const [demoPaired, setDemoPaired] = useState<"pairing" | "paired" | "dismissed">("pairing");

  useEffect(() => {
    if (livePairings) setPairings([...livePairings]);
  }, [livePairings]);

  useEffect(() => {
    if (demo || isPreview || !client) return undefined;
    const ctl = new AbortController();
    client
      .listDiscoveredChromeProfiles(ctl.signal)
      .then((page) => setDiscovered(Array.isArray(page?.profiles) ? page.profiles : []))
      .catch(() => undefined);
    return () => ctl.abort();
  }, [client, demo, isPreview]);

  const rows = useMemo<ProfileRow[]>(() => {
    if (demo) {
      return DEMO_CHROME_PROFILES.map((p) => ({
        key: String(p.id),
        label: p.label,
        detail: p.detail,
        state:
          p.state === "pairing" && demoPaired === "paired"
            ? "paired"
            : p.state === "pairing" && demoPaired === "dismissed"
              ? "unpaired"
              : p.state,
      }));
    }
    return discovered.map((p) => {
      const row: ProfileRow = {
        key: `${p.browser}:${p.profileDir}`,
        label: p.name || p.profileDir,
        detail: p.gaiaEmail ?? "no account",
        state: p.paired ? "paired" : "unpaired",
        live: p,
      };
      if (!p.paired && pairingFor(row, pairings)) row.state = "pairing";
      return row;
    });
  }, [demo, demoPaired, discovered, pairings]);

  const pickedRow = rows.find((r) => r.key === picked) ?? null;
  const activePairing = pickedRow && !demo ? pairingFor(pickedRow, pairings) : undefined;
  const code = demo ? (pickedRow?.state === "pairing" ? DEMO_CHROME_PAIRING.code : null) : (activePairing?.code ?? null);
  const server = demo
    ? DEMO_CHROME_PAIRING.server
    : serverUrl
      ? serverUrl.replace(/^https?:\/\//, "").replace(/\/+$/, "")
      : "your OpenSecond";
  const computer = demo ? DEMO_COMPUTER : "this computer";

  /** Opens the existing connect flow: an app password (IMAP) for Quick, your own Google app for Full. */
  const openGmail = async (next: GmailWay) => {
    setWay(next);
    if (isPreview || !client) {
      setFlow({ entry: GMAIL_ENTRY, catalogEntry: null });
      return;
    }
    setOpening(true);
    try {
      const page = await client.getConnectionsCatalog({ q: "gmail", space: spaceId });
      const wanted = next === "quick" ? ["imap", "gmail-imap"] : ["gmail", "google-gmail", "google"];
      const entry =
        page.entries.find((e) => wanted.includes(e.id)) ?? page.entries.find((e) => e.id.includes(next === "quick" ? "imap" : "gmail"));
      if (entry) setFlow({ entry: null, catalogEntry: entry });
      else store.getState().navigate({ kind: "connections" });
    } catch (err) {
      pushToast({ title: "Could not open Gmail setup", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setOpening(false);
    }
  };

  /** Pairs the picked Chrome profile: the server makes a pairing code and the extension opens to confirm it. */
  const pair = async () => {
    if (!pickedRow) return;
    if (demo || isPreview || !client || !pickedRow.live) {
      setDemoPaired("paired");
      pushToast({ title: `${pickedRow.label} is paired`, tone: "success" });
      return;
    }
    setPairing(true);
    try {
      const reply = await client.chromeAction({ kind: "add", label: pickedRow.label });
      if (reply.chromePairing) setPairings(reply.chromePairing);
      else if (reply.pairing) setPairings((prev) => [...prev, reply.pairing!]);
      if (reply.pairing?.link) {
        getDesktopBridge()
          .shell.openExternal(reply.pairing.link)
          .catch(() => undefined);
      }
      await store.getState().refreshRoomState();
    } catch (err) {
      pushToast({ title: "Could not start Chrome pairing", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setPairing(false);
    }
  };

  const notNow = async () => {
    if (demo || isPreview || !client) {
      setDemoPaired("dismissed");
      return;
    }
    if (activePairing) {
      try {
        const reply = await client.chromeAction({ kind: "cancel", code: activePairing.code });
        if (reply.chromePairing) setPairings(reply.chromePairing);
      } catch {
        // Nothing to undo: the code runs out on its own.
      }
    }
    setPicked(null);
  };

  return (
    <WarmPage testId="connect-gmail-chrome-page" look="w8.2">
      <ConnectHeader title="Connect Gmail & Chrome" />
      <div className="cn-body">
        <section aria-label="Connect Gmail" className="wk-card cn-col cn-cardpad min-w-0 flex-1">
          <div className="flex items-center gap-3">
            <BrandTile logo={gmailLogo} size={42} glyph={24} radius={10} />
            <div className="min-w-0 flex-1">
              <h2 className="cn-title sm">Connect Gmail</h2>
              <p className="wk-meta wk-mt">Pick a space, what I may do, and how to connect</p>
            </div>
          </div>

          <WarmLabel className="mt-4 mb-[7px]">Which space is this inbox for?</WarmLabel>
          <SpaceChips label="Which space is this inbox for?" testId="gmail-space" choices={spaces} value={spaceId} onChange={setSpaceId} />

          <WarmLabel className="mt-4 mb-[7px]">What may OpenSecond do?</WarmLabel>
          <div role="radiogroup" aria-label="What may OpenSecond do?" className="grid gap-[7px]">
            {ACCESS.map((a) => (
              <WarmOption
                key={a.id}
                testId={`gmail-access-${a.id}`}
                checked={access === a.id}
                onSelect={() => setAccess(a.id)}
                className="cn-compact !rounded-[13px] !px-3.5 !py-2.5"
                title={a.title}
                detail={a.detail}
              />
            ))}
          </div>

          <WarmLabel className="mt-4 mb-[7px]">How do you want to connect?</WarmLabel>
          <div className="grid grid-cols-2 gap-2.5">
            <div className={cn("wk-opt flex-col gap-1.5 !p-3.5", way === "quick" && "cn-on")}>
              <span className="cn-pill">About 2 min</span>
              <b>Quick</b>
              <p className="!m-0">Paste a Gmail app password. Email only: read, draft and send.</p>
              <WarmButton
                tone="sun"
                size="sm"
                block
                className="mt-1.5"
                data-testid="gmail-quick"
                disabled={opening}
                onClick={() => {
                  openGmail("quick").catch(() => undefined);
                }}
              >
                Use an app password
              </WarmButton>
            </div>
            <div className={cn("wk-opt flex-col gap-1.5 !p-3.5", way === "full" && "cn-on")}>
              <span className="cn-pill">About 5 min</span>
              <b>Full</b>
              <p className="!m-0">Your own Google app, guided step by step. Adds Calendar and Drive.</p>
              <WarmButton
                size="sm"
                block
                className="mt-1.5"
                data-testid="gmail-full"
                disabled={opening}
                onClick={() => {
                  openGmail("full").catch(() => undefined);
                }}
              >
                Set up with Google
              </WarmButton>
            </div>
          </div>
          <ConnectNote className="mt-3">
            <b className="text-[var(--eh-text)]">Why it&apos;s not one click:</b> Gmail connects with your own key, straight to {computer}.
            No middleman, so your email never passes through us.
          </ConnectNote>
        </section>

        <section aria-label="Add Chrome" className="wk-card cn-col cn-cardpad min-w-0 flex-1">
          <div className="flex items-center gap-3">
            <BrandTile logo={chromeLogo} size={42} glyph={26} radius={10} />
            <div className="min-w-0 flex-1">
              <h2 className="cn-title sm">Add Chrome</h2>
              <p className="wk-meta wk-mt">Pair a profile so teammates can use your browser</p>
            </div>
            <span className="wk-xs wk-mt">Step {pickedRow ? 2 : 1} of 3</span>
          </div>

          <WarmLabel className="mt-4 mb-[7px]">Chrome on {demo ? DEMO_COMPUTER : "this computer"}</WarmLabel>
          {rows.length === 0 ? (
            <p className="cn-box" data-testid="chrome-no-profiles">
              No Chrome profiles found yet. Install the OpenSecond extension in Chrome, then come back here.
            </p>
          ) : (
            <div role="radiogroup" aria-label="Chrome profiles" className="grid gap-[7px]">
              {rows.map((r) => (
                <button
                  key={r.key}
                  type="button"
                  role="radio"
                  aria-checked={picked === r.key}
                  data-testid={`chrome-profile-${r.key}`}
                  className="cn-pick"
                  onClick={() => setPicked(r.key)}
                >
                  <span aria-hidden="true" className={picked === r.key ? "wk-radio on" : "wk-radio"} />
                  <InitialsTile name={r.label} size={24} radius={12} />
                  <span className="min-w-0 flex-1">
                    <b className="block text-tab leading-tight">{r.label}</b>
                    <span className="wk-xs wk-mt block truncate">{r.detail}</span>
                  </span>
                  <span className="wk-xs wk-mt">{PROFILE_STATE_WORDS[r.state]}</span>
                </button>
              ))}
            </div>
          )}

          {pickedRow && pickedRow.state !== "paired" && (
            <div className="cn-isl mt-3.5" data-testid="chrome-pair-panel">
              <div className="cn-isl-in cn-browser">
                <div className="cn-browser-bar" aria-hidden="true">
                  <i />
                  <i />
                  <i />
                  <span className="cn-browser-tab">
                    <img src={chromeLogo} alt="" width={12} height={12} />
                    Pair with OpenSecond
                  </span>
                  <span className="ml-auto flex items-center gap-1.5">
                    <InitialsTile name={pickedRow.label} size={14} radius={7} />
                    {pickedRow.label}
                  </span>
                </div>
                <div className="px-[18px] pt-3.5 pb-4">
                  <b className="block text-body-lg">Pair this profile with your OpenSecond?</b>
                  <div className="cn-browser-code">
                    <span className="text-[var(--cn-muted)]">Your server</span>
                    <b>{server}</b>
                    <span className="wk-mono ml-auto font-semibold" data-testid="chrome-pair-code">
                      {code ?? "—"}
                    </span>
                  </div>
                  <p className="text-kbd text-[var(--cn-muted)]">
                    {code
                      ? "Check the code matches the one in your OpenSecond app."
                      : "Pair to get a code, then check it matches in the extension."}
                  </p>
                  <ul className="mt-1.5">
                    <li>
                      <Icon name="layout-grid" aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>
                        I work only in the <b>OpenSecond</b> tab group and the tabs it opens.
                      </span>
                    </li>
                    <li>
                      <Icon name="eye" aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>Nothing from your other tabs, and never your cookies or history.</span>
                    </li>
                    <li>
                      <Icon name="check" aria-hidden="true" className="h-3.5 w-3.5" />
                      <span>Send, pay and delete always wait for your yes.</span>
                    </li>
                  </ul>
                  <div className="mt-2 flex gap-2">
                    <WarmButton
                      tone="sun"
                      size="sm"
                      data-testid="chrome-pair"
                      disabled={pairing}
                      onClick={() => {
                        pair().catch(() => undefined);
                      }}
                    >
                      Pair
                    </WarmButton>
                    <WarmButton
                      tone="quiet"
                      size="sm"
                      data-testid="chrome-not-now"
                      onClick={() => {
                        notNow().catch(() => undefined);
                      }}
                    >
                      Not now
                    </WarmButton>
                  </div>
                </div>
              </div>
            </div>
          )}

          <ConnectNote icon="shield" className="mt-auto pt-3">
            Pages go from the extension to {computer}, then only to the AI you chose. Pause any time from the extension.
          </ConnectNote>
        </section>
      </div>

      {flow && (
        <Suspense fallback={null}>
          <ConnectFlowDialog
            entry={flow.entry}
            catalogEntry={flow.catalogEntry}
            defaultSpaceId={spaceId}
            onConnected={() => {
              setFlow(null);
              pushToast({ title: "Gmail is connected", tone: "success" });
            }}
            onClose={() => setFlow(null)}
          />
        </Suspense>
      )}
    </WarmPage>
  );
}
