import { describe, expect, it } from "vitest";
import { createLiteTokenForwarder, LITE_TOKEN_EVERY_MS } from "./liteToken";

function setup(token: string | null = "jwt-1") {
  const sent: (string | null)[] = [];
  const timers: { run: () => void; ms: number; live: boolean }[] = [];
  const state = { token };
  const forwarder = createLiteTokenForwarder({
    getToken: async () => state.token,
    put: async (value) => void sent.push(value),
    log: () => undefined,
    setInterval: (run, ms) => {
      const timer = { run, ms, live: true };
      timers.push(timer);
      return timer;
    },
    clearInterval: (timer) => void ((timer as { live: boolean }).live = false),
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  return { forwarder, sent, timers, state, settle };
}

describe("the sign-in token for Ember Lite", () => {
  it("goes on connecting, then every few minutes while signed in", async () => {
    const { forwarder, sent, timers, state, settle } = setup();
    forwarder.update({ connected: true, signedIn: true });
    await settle();
    expect(sent).toEqual(["jwt-1"]);
    expect(timers).toHaveLength(1);
    expect(timers[0]!.ms).toBe(LITE_TOKEN_EVERY_MS);
    state.token = "jwt-2";
    timers[0]!.run();
    await settle();
    expect(sent).toEqual(["jwt-1", "jwt-2"]);
    // Saying the same again starts no second timer.
    forwarder.update({ connected: true, signedIn: true });
    expect(timers).toHaveLength(1);
  });

  it("goes as null on signing out, and the timer stops", async () => {
    const { forwarder, sent, timers, settle } = setup();
    forwarder.update({ connected: true, signedIn: true });
    await settle();
    forwarder.update({ connected: true, signedIn: false });
    await settle();
    expect(sent).toEqual(["jwt-1", null]);
    expect(timers[0]!.live).toBe(false);
    expect(await forwarder.token()).toBeNull();
  });

  it("waits for Home while disconnected, and sends nothing when never signed in", async () => {
    const { forwarder, sent, settle } = setup();
    forwarder.update({ connected: false, signedIn: true });
    forwarder.update({ connected: true, signedIn: false });
    await settle();
    expect(sent).toEqual([]);
  });

  it("gives each message a fresh token while signed in", async () => {
    const { forwarder, state } = setup();
    expect(await forwarder.token()).toBeNull();
    forwarder.update({ connected: true, signedIn: true });
    state.token = "jwt-3";
    expect(await forwarder.token()).toBe("jwt-3");
    state.token = " ";
    expect(await forwarder.token()).toBeNull();
  });

  it("sends a new token at once when the account's session changes", async () => {
    const { forwarder, sent, state, settle } = setup();
    forwarder.refresh();
    await settle();
    expect(sent).toEqual([]);
    forwarder.update({ connected: true, signedIn: true });
    await settle();
    state.token = "jwt-4";
    forwarder.refresh();
    await settle();
    expect(sent).toEqual(["jwt-1", "jwt-4"]);
  });

  it("peekToken returns cached token synchronously and refreshes stale tokens in the background", async () => {
    let nowMs = 1_000;
    let fetches = 0;
    let token: string | null = "jwt-cached";
    const forwarder = createLiteTokenForwarder({
      getToken: async () => {
        fetches += 1;
        return token;
      },
      put: async () => undefined,
      log: () => undefined,
      now: () => nowMs,
      staleMs: 50_000,
      setInterval: () => ({}),
      clearInterval: () => undefined,
    });
    expect(forwarder.peekToken()).toBeNull();
    forwarder.update({ connected: true, signedIn: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(fetches).toBe(1);
    expect(forwarder.peekToken()).toBe("jwt-cached");
    expect(fetches).toBe(1);

    // Past staleMs: returns existing token immediately and kicks off background refresh.
    nowMs += 60_000;
    token = "jwt-fresh";
    expect(forwarder.peekToken()).toBe("jwt-cached");
    await new Promise((r) => setTimeout(r, 0));
    expect(fetches).toBe(2);
    expect(forwarder.peekToken()).toBe("jwt-fresh");

    // Signing out clears the cached token immediately.
    forwarder.update({ connected: true, signedIn: false });
    expect(forwarder.peekToken()).toBeNull();
  });
});
