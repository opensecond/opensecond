import { describe, expect, it } from "vitest";
import { createApi, LITE_TOKEN_HEADER, type BuiltinAiView, type EngineSetupJob, type FocusConfigView } from "@/api";
import { fakeApi, json } from "@/test/fakes";

const status = {
  enabled: true,
  mode: "auto_lite" as const,
  configuredMode: "auto_lite" as const,
  label: "Ember Lite",
  perceiveReady: false,
  structuredConfigured: false,
  abstainedTurns: 0,
};
const config: FocusConfigView = { enabled: true, status };

describe("Focus's endpoints", () => {
  it("reads Focus and turns it off", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/plugins/focus/config", () => json(200, config));
    server.on("PUT", "/api/plugins/focus/config", () => json(200, { enabled: false, status: { ...status, enabled: false, label: "Off" } }));

    expect(await api.focus.config()).toEqual(config);
    const after = await api.focus.setConfig({ enabled: false });
    expect([after.enabled, after.status.enabled, after.status.label]).toEqual([false, false, "Off"]);
    expect(server.to("/api/plugins/focus/config")[1]).toMatchObject({ method: "PUT", body: { enabled: false } });
  });

  it("hands Home the sign-in token, and null on signing out", async () => {
    const { server, api } = fakeApi();
    server.on("PUT", "/api/account/lite-token", (request) =>
      json(200, { signedIn: (request.body as { token: string | null }).token !== null }),
    );
    expect(await api.focus.putLiteToken("jwt-1")).toEqual({ signedIn: true });
    expect(await api.focus.putLiteToken(null)).toEqual({ signedIn: false });
    expect(server.to("/api/account/lite-token").map((r) => r.body)).toEqual([{ token: "jwt-1" }, { token: null }]);
  });
});

describe("Built-in AI's endpoints", () => {
  const view: BuiltinAiView = {
    mode: "ember_lite",
    inEffect: "off",
    hint: "Sign in to use Ember Lite",
    liteUrl: "https://lite.opensecond.ai/v1/chat/completions",
    signedIn: false,
    localReady: false,
    customKeySaved: false,
    setByServer: false,
  };

  it("reads, saves and tests how the built-in services run", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/settings/builtin-ai", () => json(200, view));
    server.on("PUT", "/api/settings/builtin-ai", () => json(200, { ...view, mode: "custom", inEffect: "custom", hint: null }));
    server.on("POST", "/api/settings/builtin-ai/test", () =>
      json(200, { ok: true, mode: "ember_lite", message: "It read it.", latencyMs: 840 }),
    );

    expect(await api.settings.builtinAi()).toEqual(view);
    const update = { mode: "custom" as const, customUrl: "https://example.com/v1", customModel: "m", customKey: "k" };
    expect((await api.settings.setBuiltinAi(update)).inEffect).toBe("custom");
    expect(server.to("/api/settings/builtin-ai")[1]).toMatchObject({ method: "PUT", body: update });
    expect(await api.settings.testBuiltinAi()).toMatchObject({ ok: true, message: "It read it." });
    expect(await api.settings.testBuiltinAi({ mode: "local" })).toMatchObject({ ok: true });
    expect(server.to("/api/settings/builtin-ai/test").map((r) => r.body)).toEqual([{}, { mode: "local" }]);
  });
});

describe("a message with the sign-in token", () => {
  it("carries it in its header when there is one, and no header when not", async () => {
    const { server, http } = fakeApi();
    server.on("POST", "/api/talk", () => json(200, { ok: true, started: true }));
    let token: string | null = "jwt-2";
    const api = createApi(http, { liteToken: () => token });
    await api.chat.talk({ text: "hi", files: [], room: 1 });
    token = null;
    await api.chat.talk({ text: "again", files: [], room: 1 });
    const [first, second] = server.to("/api/talk");
    expect(first!.headers[LITE_TOKEN_HEADER.toLowerCase()]).toBe("jwt-2");
    expect(second!.headers[LITE_TOKEN_HEADER.toLowerCase()]).toBeUndefined();
  });

  it("still goes when the token can't be read", async () => {
    const { server, http } = fakeApi();
    server.on("POST", "/api/talk", () => json(200, { ok: true, started: true }));
    const api = createApi(http, {
      liteToken: () => {
        throw new Error("no account");
      },
    });
    expect(await api.chat.talk({ text: "hi", files: [], room: 1 })).toEqual({ ok: true, started: true });
  });
});

describe("engine setup's endpoints", () => {
  it("starts a job on the device and reads it back", async () => {
    const { server, api } = fakeApi();
    const job: EngineSetupJob = {
      jobId: "j1",
      machine: "ws",
      deviceLabel: "Workstation",
      engine: "acp",
      state: "running",
      steps: [],
      startedAt: "2026-12-09T10:00:00Z",
    };
    server.on("POST", "/api/runners/ws/setup-engine", () => json(200, job));
    server.on("GET", "/api/runners/ws/setup-engine/j1", () => json(200, { ...job, state: "ready" }));
    expect(await api.engineSetup.start("ws", "acp")).toEqual(job);
    expect(server.to("/api/runners/ws/setup-engine")[0]!.body).toEqual({ engine: "acp" });
    expect((await api.engineSetup.job("ws", "j1")).state).toBe("ready");
  });
});
