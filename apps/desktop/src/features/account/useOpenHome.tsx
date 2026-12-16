import { useCallback, useMemo, useState, type ReactNode } from "react";
import { Button, Dialog, Input, useToast } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountLinkedMachine, SessionTokens } from "@/shared/ipc.ts";
import { pairHomeByCode, pairHomeWithAccount, planHomeOpen } from "./openHome.ts";

export interface OpenHomeController {
  /** Opens `home`: at once with a session this computer holds, else on the account, else after its pairing code. */
  open: (home: AccountLinkedMachine) => void;
  /** The Home being opened, while it is. */
  openingId: string | null;
  /** The pairing-code prompt, to render once. */
  dialog: ReactNode;
}

/**
 * Opening the account's Homes with one click: no address to type, and no pairing code either: the first time, this
 * computer pairs on the account. A Home that doesn't take the account yet (an older one) asks for its code instead.
 */
export function useOpenHome(onOpened: (session: SessionTokens) => void | Promise<void>): OpenHomeController {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();
  const [openingId, setOpeningId] = useState<string | null>(null);
  const [asking, setAsking] = useState<{ home: AccountLinkedMachine; relayUrl: string; why?: string } | null>(null);
  const [code, setCode] = useState("");
  const [pairing, setPairing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const finish = useCallback(
    async (home: AccountLinkedMachine, session: SessionTokens) => {
      await onOpened(session);
      pushToast({ title: `Opened ${home.name}`, tone: "success" });
    },
    [onOpened, pushToast],
  );

  const open = useCallback(
    (home: AccountLinkedMachine) => {
      setOpeningId(home.id);
      planHomeOpen(home, bridge)
        .then(async (plan) => {
          if (plan.kind === "session") {
            await finish(home, plan.session);
            return;
          }
          const paired = await pairHomeWithAccount(home, bridge);
          if (paired?.ok) {
            await finish(home, paired.session);
            return;
          }
          if (paired && !paired.wantsCode) throw new Error(paired.message);
          setCode("");
          setError(null);
          setAsking({
            home,
            relayUrl: plan.relayUrl,
            ...(paired ? { why: `${home.name} didn't let this computer in with your account: it may run an older version.` } : {}),
          });
        })
        .catch((err: unknown) => {
          pushToast({
            title: `Could not open ${home.name}`,
            description: err instanceof Error ? err.message : String(err),
            tone: "danger",
          });
        })
        .finally(() => setOpeningId(null));
    },
    [bridge, finish, pushToast],
  );

  const submit = async () => {
    if (!asking) return;
    setPairing(true);
    setError(null);
    try {
      const session = await pairHomeByCode(asking.relayUrl, code, bridge);
      setAsking(null);
      await finish(asking.home, session);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setPairing(false);
    }
  };

  const dialog = (
    <Dialog
      open={asking !== null}
      onOpenChange={(next) => {
        if (!next && !pairing) setAsking(null);
      }}
      size="sm"
      title={asking ? `Open ${asking.home.name}` : "Open your OpenSecond server"}
      description={`${asking?.why ? `${asking.why} ` : ""}Enter the pairing code from Settings › Devices on that computer. No address needed.`}
      footer={
        <>
          <Button size="sm" variant="ghost" disabled={pairing} onClick={() => setAsking(null)}>
            Cancel
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={pairing}
            data-testid="open-home-pair-submit"
            onClick={() => {
              submit().catch(() => undefined);
            }}
          >
            Pair and open
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit().catch(() => undefined);
        }}
      >
        <Input
          label="Pairing code"
          data-testid="open-home-pair-code"
          value={code}
          autoFocus
          placeholder="ABCD-EFGH"
          onChange={(e) => setCode(e.target.value)}
        />
        {error && (
          <div role="alert" className="text-caption text-[var(--eh-danger)]">
            {error}
          </div>
        )}
      </form>
    </Dialog>
  );

  return { open, openingId, dialog };
}
