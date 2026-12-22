import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { relayConnectHint } from "@/api/account.ts";
import { ConnectScreen } from "@/app/ConnectScreen.tsx";
import { startupServerOrder } from "@/app/startupServers.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import { pairCodeOf, planHomeOpen, type HomeOpenBridge } from "@/features/account/openHome.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, AccountLinkedMachine, HomeAccountPairResult, HomePairRequest, SessionTokens } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

const originalBridge = window.opensecond;

afterEach(() => {
  cleanup();
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

const PAIRED = "a".repeat(32);
const UNPAIRED = "b".repeat(32);
const DEVICE = "c".repeat(32);

function machine(id: string, name: string, extra: Partial<AccountLinkedMachine> = {}): AccountLinkedMachine {
  return {
    id,
    publicKey: `${name}-key`,
    name,
    relayUrl: `wss://relay.example.com/v1/sealed/${id}`,
    connected: true,
    lastSeen: 1_795_000_000_000,
    linkedAt: 1_795_000_000_000,
    ...extra,
  };
}

const MACHINES = [
  machine(PAIRED, "Studio"),
  machine(DEVICE, "Laptop", { role: "device", homeMachineId: PAIRED }),
  machine(UNPAIRED, "Office"),
];

function signedIn(machines: AccountLinkedMachine[]): AccountAuthState {
  const account = {
    key: "acct",
    issuer: "https://issuer.example.com",
    clientId: "client",
    directoryUrl: "https://relay.example.com",
    accountId: "user_1",
    relayDomain: "relay.example.com",
    email: "person@example.com",
    name: null,
    expiresAt: 0,
  };
  return {
    configured: true,
    defaultConfig: null,
    phase: "signed_in",
    activeAccount: account,
    accounts: [account],
    signIn: null,
    machines,
    fetchingMachines: false,
    error: null,
  };
}

function sealedSession(id: string, access: string): SessionTokens {
  return { serverUrl: `opensecond-home://${id}`, accessToken: access, refreshToken: `${access}-refresh`, machineId: id };
}

/**
 * A bridge with these saved sessions, whose Home pairing answers with a new sealed session; with `account`, it pairs on the
 * account too, answering as `account` says.
 */
function bridgeWith(saved: SessionTokens[], account?: (id: string) => HomeAccountPairResult) {
  const sessions = new Map(saved.map((s) => [s.serverUrl, s]));
  const pair = vi.fn((request: HomePairRequest) => {
    const id = /\/v1\/sealed\/([a-z2-7]{32})$/.exec(request.relayUrl)![1]!;
    const session = sealedSession(id, "paired-access");
    sessions.set(session.serverUrl, session);
    return Promise.resolve(session);
  });
  const base = getDesktopBridge();
  window.opensecond = {
    ...base,
    credentials: {
      ...base.credentials,
      getSession: (url) => Promise.resolve(sessions.get(url.replace(/\/+$/, "")) ?? null),
      listServers: () => Promise.resolve([...sessions.keys()]),
    },
    homes: account ? { pair, pairWithAccount: vi.fn((id: string) => Promise.resolve(account(id))) } : { pair },
    account: {
      ...base.account,
      getStatus: () => Promise.resolve(signedIn(MACHINES)),
      listMachines: () => Promise.resolve(MACHINES),
      onChange: () => () => undefined,
    },
  };
  return { pair, sessions };
}

function mountPanel(variant: "settings" | "devices") {
  const store = createWorkspaceStore({ fetchImpl: () => Promise.reject(new TypeError("offline")) });
  const connect = vi.fn(() => Promise.resolve());
  store.setState({ connect });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <AccountSignInPanel variant={variant} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { store, connect };
}

describe("relayConnectHint", () => {
  it("prefers regional gatewayUrl and keeps a fallback sealed relay address whole", () => {
    expect(relayConnectHint(machine(PAIRED, "Studio"))).toBe(`wss://relay.example.com/v1/sealed/${PAIRED}`);
    expect(relayConnectHint(machine(PAIRED, "Studio", { relayUrl: " https://home.example.com " }))).toBe("https://home.example.com");
    expect(
      relayConnectHint(
        machine(PAIRED, "Studio", {
          gatewayUrl: "https://eu-central.relay.example.com/",
          region: "eu-central",
        }),
      ),
    ).toBe(`wss://eu-central.relay.example.com/v1/sealed/${PAIRED}`);
  });
});

describe("planHomeOpen", () => {
  const bridgeOf = (saved: SessionTokens[]): HomeOpenBridge => {
    const map = new Map(saved.map((s) => [s.serverUrl, s]));
    return {
      credentials: {
        getSession: (url) => Promise.resolve(map.get(url) ?? null),
        setSession: () => Promise.resolve(),
        clearSession: () => Promise.resolve(),
        listServers: () => Promise.resolve([...map.keys()]),
      },
    };
  };

  it("opens a Home with a sealed session at once", async () => {
    const held = sealedSession(PAIRED, "held");
    expect(await planHomeOpen(machine(PAIRED, "Studio"), bridgeOf([held]), () => Promise.resolve(false))).toEqual({
      kind: "session",
      session: held,
    });
  });

  it("opens a session paired at a direct address when that address answers, and asks for the code when it doesn't", async () => {
    const direct: SessionTokens = { serverUrl: "http://192.168.1.10:18990", accessToken: "lan", machineId: PAIRED };
    const home = machine(PAIRED, "Studio");
    expect(await planHomeOpen(home, bridgeOf([direct]), () => Promise.resolve(true))).toEqual({ kind: "session", session: direct });
    expect(await planHomeOpen(home, bridgeOf([direct]), () => Promise.resolve(false))).toEqual({ kind: "pair", relayUrl: home.relayUrl });
  });

  it("opens this computer's own server without asking it", async () => {
    const local: SessionTokens = { serverUrl: "http://127.0.0.1:18990", accessToken: "local", machineId: PAIRED };
    const probe = vi.fn(() => Promise.resolve(false));
    expect(await planHomeOpen(machine(PAIRED, "Studio"), bridgeOf([local]), probe)).toEqual({ kind: "session", session: local });
    expect(probe).not.toHaveBeenCalled();
  });

  it("asks for a code for an unpaired Home, and refuses one with no relay address", async () => {
    const home = machine(UNPAIRED, "Office");
    expect(await planHomeOpen(home, bridgeOf([]))).toEqual({ kind: "pair", relayUrl: home.relayUrl });
    await expect(planHomeOpen(machine(UNPAIRED, "Office", { relayUrl: "" }), bridgeOf([]))).rejects.toThrow(/no relay address/);
  });

  it("reads a code typed or pasted in a pairing link", () => {
    expect(pairCodeOf(" ABCD-EFGH ")).toBe("ABCD-EFGH");
    expect(pairCodeOf("https://opensecond.ai/pair#code=WXYZ-2345&v=1")).toBe("WXYZ-2345");
  });
});

describe("Open on the account's Homes", () => {
  it.each(["settings", "devices"] as const)("opens a paired Home in one click from %s, with no Open on a Device", async (variant) => {
    bridgeWith([sealedSession(PAIRED, "held")]);
    const { store, connect } = mountPanel(variant);

    fireEvent.click(await screen.findByTestId(`open-home-${PAIRED}`));
    await waitFor(() => expect(connect).toHaveBeenCalledTimes(1));
    expect(connect).toHaveBeenCalledWith(
      expect.objectContaining({ primaryUrl: `opensecond-home://${PAIRED}`, accessToken: "held", session: sealedSession(PAIRED, "held") }),
    );
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(screen.queryByTestId(`open-home-${DEVICE}`)).toBeNull();
    expect(screen.getByTestId(`account-computer-${DEVICE}`)).toHaveTextContent("Joined Studio");
    expect(screen.queryByTestId("open-home-pair-code")).toBeNull();
  });

  it.each(["settings", "devices"] as const)(
    "asks only for the code of an unpaired Home from %s, pairs over its relay and opens it",
    async (variant) => {
      const { pair } = bridgeWith([]);
      const { connect } = mountPanel(variant);

      fireEvent.click(await screen.findByTestId(`open-home-${UNPAIRED}`));
      const code = await screen.findByTestId("open-home-pair-code");
      // A code is all it asks: no address field.
      expect(screen.queryByPlaceholderText(/127\.0\.0\.1|http/)).toBeNull();
      expect(screen.getByRole("dialog")).toHaveTextContent("Open Office");
      fireEvent.change(code, { target: { value: "ABCD-EFGH" } });
      fireEvent.click(screen.getByTestId("open-home-pair-submit"));

      await waitFor(() =>
        expect(pair).toHaveBeenCalledWith({ relayUrl: `wss://relay.example.com/v1/sealed/${UNPAIRED}`, code: "ABCD-EFGH" }),
      );
      await waitFor(() =>
        expect(connect).toHaveBeenCalledWith(
          expect.objectContaining({ primaryUrl: `opensecond-home://${UNPAIRED}`, accessToken: "paired-access" }),
        ),
      );
      await waitFor(() => expect(screen.queryByTestId("open-home-pair-code")).toBeNull());
    },
  );

  it("shows why a code was refused and keeps the prompt open", async () => {
    const { pair } = bridgeWith([]);
    pair.mockImplementationOnce(() => Promise.reject(new Error("That code isn't right.")));
    const { connect } = mountPanel("settings");
    fireEvent.click(await screen.findByTestId(`open-home-${UNPAIRED}`));
    fireEvent.change(await screen.findByTestId("open-home-pair-code"), { target: { value: "WRONG-CODE" } });
    fireEvent.click(screen.getByTestId("open-home-pair-submit"));
    expect(await screen.findByRole("alert")).toHaveTextContent("That code isn't right.");
    expect(connect).not.toHaveBeenCalled();
  });

  it("opens paired and unpaired Homes from the Connect screen", async () => {
    const { pair } = bridgeWith([sealedSession(PAIRED, "held")]);
    const onConnected = vi.fn();
    const store = createWorkspaceStore({});
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ConnectScreen
              initialServerUrl="http://127.0.0.1:18990"
              hutStatus={null}
              onStartHut={vi.fn()}
              onStopHut={vi.fn()}
              onMintLocalPairCode={vi.fn()}
              onSaveSession={vi.fn()}
              onConnected={onConnected}
              onNavigateRoute={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByTestId("connect-remote-disclosure-toggle"));

    fireEvent.click(await screen.findByTestId(`open-home-${PAIRED}`));
    await waitFor(() => expect(onConnected).toHaveBeenCalledWith(`opensecond-home://${PAIRED}`, sealedSession(PAIRED, "held")));

    fireEvent.click(screen.getByTestId(`open-home-${UNPAIRED}`));
    fireEvent.change(await screen.findByTestId("open-home-pair-code"), { target: { value: "ABCD-EFGH" } });
    fireEvent.click(screen.getByTestId("open-home-pair-submit"));
    await waitFor(() => expect(pair).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(onConnected).toHaveBeenLastCalledWith(`opensecond-home://${UNPAIRED}`, sealedSession(UNPAIRED, "paired-access")),
    );
    store.getState().dispose();
  });
});

describe("Open a Home on the account, with no code", () => {
  it("pairs an unpaired Home on the account and opens it, with no code prompt", async () => {
    const account = vi.fn((id: string): HomeAccountPairResult => ({ ok: true, session: sealedSession(id, "account-access") }));
    const { pair } = bridgeWith([], account);
    const { connect } = mountPanel("settings");
    fireEvent.click(await screen.findByTestId(`open-home-${UNPAIRED}`));
    await waitFor(() =>
      expect(connect).toHaveBeenCalledWith(
        expect.objectContaining({ primaryUrl: `opensecond-home://${UNPAIRED}`, accessToken: "account-access" }),
      ),
    );
    expect(account).toHaveBeenCalledWith(UNPAIRED);
    expect(pair).not.toHaveBeenCalled();
    expect(screen.queryByTestId("open-home-pair-code")).toBeNull();
  });

  it("never asks the account for a Home it already holds a session for", async () => {
    const account = vi.fn((id: string): HomeAccountPairResult => ({ ok: true, session: sealedSession(id, "account-access") }));
    bridgeWith([sealedSession(PAIRED, "held")], account);
    const { connect } = mountPanel("settings");
    fireEvent.click(await screen.findByTestId(`open-home-${PAIRED}`));
    await waitFor(() => expect(connect).toHaveBeenCalledWith(expect.objectContaining({ accessToken: "held" })));
    expect(account).not.toHaveBeenCalled();
  });

  it.each([403, 404, null])("falls back to the code prompt, saying why, when the Home answers %s", async (status) => {
    const { pair } = bridgeWith([], () => ({ ok: false, wantsCode: true, status, message: "Link this computer first." }));
    const { connect } = mountPanel("settings");
    fireEvent.click(await screen.findByTestId(`open-home-${UNPAIRED}`));
    const code = await screen.findByTestId("open-home-pair-code");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      /Office didn't let this computer in with your account: it may run an older version/,
    );
    fireEvent.change(code, { target: { value: "ABCD-EFGH" } });
    fireEvent.click(screen.getByTestId("open-home-pair-submit"));
    await waitFor(() => expect(pair).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(connect).toHaveBeenCalledWith(expect.objectContaining({ accessToken: "paired-access" })));
  });

  it.each([
    [401, "You're signed out of your account. Sign in again."],
    [503, "Your account can't be checked right now. Try again in a minute."],
  ])("says why on a %i, with no code prompt", async (status, message) => {
    const { pair } = bridgeWith([], () => ({ ok: false, wantsCode: false, status, message }));
    const { connect } = mountPanel("settings");
    fireEvent.click(await screen.findByTestId(`open-home-${UNPAIRED}`));
    expect(await screen.findByText(message)).toBeInTheDocument();
    expect(screen.queryByTestId("open-home-pair-code")).toBeNull();
    expect(pair).not.toHaveBeenCalled();
    expect(connect).not.toHaveBeenCalled();
  });
});

describe("startup order", () => {
  it("tries the server opened last before this computer's own, then the rest, each once", () => {
    const home = `opensecond-home://${PAIRED}`;
    expect(startupServerOrder(home, "http://127.0.0.1:18990", ["http://127.0.0.1:18990", home, "http://192.168.1.10:18990"])).toEqual([
      home,
      "http://127.0.0.1:18990",
      "http://192.168.1.10:18990",
    ]);
    expect(startupServerOrder(null, "http://127.0.0.1:18990/", ["http://127.0.0.1:18990"])).toEqual(["http://127.0.0.1:18990/"]);
    expect(startupServerOrder(undefined, null, [])).toEqual([]);
  });

  it("remembers the server the workspace opened as the one to open first", async () => {
    const setLastServer = vi.fn(() => Promise.resolve());
    const base = getDesktopBridge();
    window.opensecond = { ...base, credentials: { ...base.credentials, setLastServer } };
    const store = createWorkspaceStore({ fetchImpl: () => Promise.reject(new TypeError("offline")) });
    await store.getState().connect({ primaryUrl: `opensecond-home://${PAIRED}/`, accessToken: "held" });
    expect(setLastServer).toHaveBeenCalledWith(`opensecond-home://${PAIRED}`);
    store.getState().dispose();
  });
});
