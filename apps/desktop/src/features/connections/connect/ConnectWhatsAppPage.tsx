import { useEffect, useMemo, useState } from "react";
import type { WhatsAppLink, WhatsAppState } from "@/api/types.ts";
import { Icon, InitialsTile, useToast } from "@/design-system/index.ts";
import whatsappLogo from "@/design-system/logos/whatsapp.svg";
import { WarmButton, WarmDot, WarmPage, WarmSwitch, WarmTag } from "@/design-system/warm/Warm.tsx";
import { PREVIEW_WHATSAPP } from "@/features/phase4PreviewData.ts";
import { QrMatrixSvg } from "@/features/settings/QrMatrixSvg.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { DEMO_COMPUTER, DEMO_WHATSAPP_CHATS, DEMO_WHATSAPP_NUMBER } from "./connectDemo.ts";
import { ConnectHeader } from "./connectParts.tsx";

const POLL_MS = 3_000;

export type WhatsAppWay = "asYou" | "ownNumber";

interface ChatRow {
  id: string;
  name: string;
  detail: string;
  pending: boolean;
}

function isLink(res: unknown): res is WhatsAppLink {
  return typeof res === "object" && res !== null && "text" in res && !("ok" in res);
}

function chatRows(state: WhatsAppState | null): ChatRow[] {
  return (state?.chats ?? []).map((c) => ({
    id: c.id,
    name: c.name,
    detail:
      c.status === "pending"
        ? `${c.kind === "group" ? "Group" : "Chat"} · waiting for your OK`
        : `${c.kind === "group" ? "Group" : "Direct messages"} · ${c.status}`,
    pending: c.status === "pending",
  }));
}

/**
 * Apps › Connect WhatsApp (W8.3): "As you" (it writes in your WhatsApp, each message after your OK) or "Its own number"
 * (it answers where it is mentioned, only in chats you allow). Both link the way WhatsApp Web does: scan the code.
 */
export function ConnectWhatsAppPage() {
  const store = useWorkspaceStoreApi();
  const demo = useWarmDemo();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();

  const [way, setWay] = useState<WhatsAppWay>("asYou");
  const [wa, setWa] = useState<WhatsAppState | null>(isPreview ? PREVIEW_WHATSAPP : null);
  const [link, setLink] = useState<WhatsAppLink | null>(null);
  const [demoChats, setDemoChats] = useState<ChatRow[]>(() => DEMO_WHATSAPP_CHATS.map((c) => ({ ...c })));
  const [demoOff, setDemoOff] = useState<ReadonlySet<string>>(new Set());

  const live = !demo && !isPreview && Boolean(client);
  const linked = wa?.state === "open";

  // Ask for a linking code once, the first time the page opens and nothing is linked yet.
  useEffect(() => {
    if (!live || !client) return undefined;
    let active = true;
    client
      .getWhatsApp()
      .then(async (state) => {
        if (!active) return;
        setWa(state);
        if (state.state === "open") return;
        const res = await client.whatsappAction({ kind: "qr" });
        if (active && isLink(res)) setLink(res);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [client, live]);

  // Until the phone scans it, keep checking whether it linked.
  useEffect(() => {
    if (!live || !client || linked) return undefined;
    const timer = window.setInterval(() => {
      client
        .getWhatsApp()
        .then((next) => {
          setWa(next);
          if (next.state === "open") pushToast({ title: "WhatsApp is linked", tone: "success" });
        })
        .catch(() => undefined);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [client, linked, live, pushToast]);

  const rows = useMemo(() => (demo ? demoChats : chatRows(wa)), [demo, demoChats, wa]);
  const number = demo ? DEMO_WHATSAPP_NUMBER : linked ? (wa?.number ?? null) : null;
  const computer = demo ? DEMO_COMPUTER : "this computer";
  const qrValue = demo ? "opensecond-demo-whatsapp-link" : (link?.qr ?? link?.code ?? null);

  /** Allowing a chat happens in WhatsApp's setup for now; the demo shows the answer straight away. */
  const decide = (row: ChatRow, allow: boolean) => {
    if (demo) {
      setDemoChats((prev) =>
        allow
          ? prev.map((c) => (c.id === row.id ? { ...c, pending: false, detail: "Allowed · just now" } : c))
          : prev.filter((c) => c.id !== row.id),
      );
      return;
    }
    store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "whatsapp" });
  };

  return (
    <WarmPage testId="connect-whatsapp-page" look="w8.3">
      <ConnectHeader title="Connect WhatsApp" />
      <div className="wk-scroll">
        <div className="flex flex-col gap-[18px] px-8 py-[22px]">
          <div className="flex items-center gap-3.5">
            <img src={whatsappLogo} alt="" aria-hidden="true" width={40} height={40} />
            <div className="min-w-0 flex-1">
              <h1 className="cn-title">How should I use WhatsApp?</h1>
              <p className="wk-mt text-tab">Pick one or both, now or later. Both link the way WhatsApp Web does.</p>
            </div>
          </div>

          <div role="radiogroup" aria-label="How should I use WhatsApp?" className="grid grid-cols-2 gap-4">
            <button
              type="button"
              role="radio"
              aria-checked={way === "asYou"}
              data-testid="whatsapp-way-as-you"
              className="wk-opt cn-how"
              onClick={() => setWay("asYou")}
            >
              <span className="flex items-center">
                <b className="flex-1 !text-header">As you</b>
                <span aria-hidden="true" className={way === "asYou" ? "wk-radio on" : "wk-radio"} />
              </span>
              <p className="!mt-1 !text-list">I write messages in your own WhatsApp, and you OK each one before it&apos;s sent.</p>
              <q>Tell Dana I&apos;ll be 20 minutes late</q>
              <span className="cn-facts">
                <span>
                  <b>Setup</b> <span className="wk-mt">· scan a code with your phone, 1 min</span>
                </span>
                <span>
                  <b>Sends</b> <span className="wk-mt">· only after your yes, every time</span>
                </span>
                <span>
                  <b>Reads</b> <span className="wk-mt">· only the chat I&apos;m writing in</span>
                </span>
              </span>
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={way === "ownNumber"}
              data-testid="whatsapp-way-own-number"
              className="wk-opt cn-how"
              onClick={() => setWay("ownNumber")}
            >
              <span className="flex items-center">
                <b className="flex-1 !text-header">Its own number</b>
                <span aria-hidden="true" className={way === "ownNumber" ? "wk-radio on" : "wk-radio"} />
              </span>
              <p className="!mt-1 !text-list">
                I get a WhatsApp number of my own. Add me to a group and I answer when someone mentions me.
              </p>
              <q>@OpenSecond what did we decide on Friday?</q>
              <span className="cn-facts">
                <span>
                  <b>Setup</b> <span className="wk-mt">· a spare number or eSIM, 5 min</span>
                </span>
                <span>
                  <b>Answers</b> <span className="wk-mt">· only in chats you allowed</span>
                </span>
                <span>
                  <b>Pace</b> <span className="wk-mt">· slow and capped, so the number stays safe</span>
                </span>
              </span>
            </button>
          </div>

          <div className="grid grid-cols-2 items-start gap-4">
            <section aria-label="Link with your phone" className="wk-card flex items-start gap-5 px-5 py-[18px]">
              <div className="cn-isl">
                <div className="cn-isl-in cn-qr" data-testid="whatsapp-qr">
                  {qrValue ? (
                    <QrMatrixSvg value={qrValue} sizePx={150} label="WhatsApp linking code" />
                  ) : (
                    <div className="grid h-[150px] w-[150px] place-items-center text-[var(--cn-muted)]">
                      <Icon
                        name={linked ? "check-circle" : "loader"}
                        aria-hidden="true"
                        className={linked ? "h-6 w-6" : "h-5 w-5 animate-spin"}
                      />
                    </div>
                  )}
                </div>
              </div>
              <div className="min-w-0 flex-1">
                <b className="text-body-lg">{way === "asYou" ? "As you" : "Its own number"} · link with your phone</b>
                <ol className="wk-mt mt-2 list-decimal pl-[18px] text-list leading-[1.55]">
                  <li>Open WhatsApp on {way === "asYou" ? "your phone" : "the phone with its number"}</li>
                  <li>
                    Tap <b className="text-[var(--eh-text)]">Settings › Linked devices</b>
                  </li>
                  <li>
                    Tap <b className="text-[var(--eh-text)]">Link a device</b> and scan this code
                  </li>
                </ol>
                <p className="wk-xs wk-mt mt-2.5 flex items-center gap-[7px]" data-testid="whatsapp-link-status">
                  {linked ? (
                    <>
                      <WarmDot tone="ok" />
                      Linked{wa?.number ? ` as ${wa.number}` : ""}
                    </>
                  ) : (
                    <>
                      <Icon name="loader" aria-hidden="true" className="h-3.5 w-3.5 animate-spin" />
                      Waiting for your phone · the code refreshes every 20 s
                    </>
                  )}
                </p>
                <p className="cn-box mt-3">Guard keeps personal chats on {computer}. They never go to the cloud.</p>
              </div>
            </section>

            <section aria-label="Where may I answer?" className="wk-card px-5 pt-4 pb-2">
              <div className="flex items-center gap-2.5">
                <b className="flex-1 text-body-lg">Its own number · where may I answer?</b>
                {number && (
                  <WarmTag tone="ok" dot strong testId="whatsapp-number">
                    {number}
                  </WarmTag>
                )}
              </div>
              <p className="wk-meta wk-mt mt-[3px] mb-2">
                Add the number to a group and it shows up here for you to allow. Anywhere else, I don&apos;t read a thing.
              </p>
              {rows.length === 0 ? (
                <p className="cn-row wk-meta wk-mt" data-testid="whatsapp-no-chats">
                  No groups yet. Once the number is linked, groups that add it show up here.
                </p>
              ) : (
                rows.map((r) => (
                  <div key={r.id} className="cn-row" data-testid={`whatsapp-chat-${r.id}`}>
                    <InitialsTile name={r.name.replace(/&/g, "")} size={32} radius={16} />
                    <div>
                      <b>{r.name}</b>
                      <p>{r.detail}</p>
                    </div>
                    {r.pending ? (
                      <>
                        <WarmButton tone="quiet" size="sm" data-testid={`whatsapp-deny-${r.id}`} onClick={() => decide(r, false)}>
                          Don&apos;t allow
                        </WarmButton>
                        <WarmButton tone="sun" size="sm" data-testid={`whatsapp-allow-${r.id}`} onClick={() => decide(r, true)}>
                          Allow
                        </WarmButton>
                      </>
                    ) : (
                      <WarmSwitch
                        label={`Answer in ${r.name}`}
                        testId={`whatsapp-switch-${r.id}`}
                        checked={!demoOff.has(r.id)}
                        disabled={!demo}
                        onChange={(on) =>
                          setDemoOff((prev) => {
                            const next = new Set(prev);
                            if (on) next.delete(r.id);
                            else next.add(r.id);
                            return next;
                          })
                        }
                      />
                    )}
                  </div>
                ))
              )}
            </section>
          </div>
        </div>
      </div>
    </WarmPage>
  );
}
