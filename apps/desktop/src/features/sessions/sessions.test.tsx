import { cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { createInitialSessionState, decodeSessionLiveEvent, reduceSessionStream } from "./sessionStream.ts";

afterEach(() => {
  cleanup();
});

describe("Session SSE event decoder & stream reducer", () => {
  it("decodes head, step, delta, think, and tokens events cleanly and hands off without duplicate text", () => {
    const headEvt = decodeSessionLiveEvent(
      "message",
      JSON.stringify({ type: "head", session: { id: "r-1", title: "Live fix", status: "running", running: true } }),
    );
    const thinkEvt = decodeSessionLiveEvent("think", JSON.stringify({ turn: "t1", text: "Checking failing test", start: true }));
    const delta1 = decodeSessionLiveEvent("delta", JSON.stringify({ turn: "t1", text: "Found ", start: true }));
    const delta2 = decodeSessionLiveEvent("delta", JSON.stringify({ turn: "t1", text: "root cause." }));
    const tokEvt = decodeSessionLiveEvent("tokens", JSON.stringify({ turn: "t1", tokens: 950 }));
    const stepEvt = decodeSessionLiveEvent(
      "step",
      JSON.stringify({ step: { seq: 1, turn: "t1", at: "2026-12-03T08:00:00Z", kind: "assistant", text: "Found root cause." } }),
    );

    let st = createInitialSessionState(null, []);
    if (headEvt) st = reduceSessionStream(st, headEvt);
    if (thinkEvt) st = reduceSessionStream(st, thinkEvt);
    if (delta1) st = reduceSessionStream(st, delta1);
    if (delta2) st = reduceSessionStream(st, delta2);
    if (tokEvt) st = reduceSessionStream(st, tokEvt);

    expect(st.thinkingText).toBe("Checking failing test");
    expect(st.streamingText).toBe("Found root cause.");
    expect(st.tokens).toBe(950);

    // Authoritative step arrival clears transient streaming & thinking buffers
    if (stepEvt) st = reduceSessionStream(st, stepEvt);
    expect(st.steps).toHaveLength(1);
    expect(st.streamingText).toBe("");
    expect(st.thinkingText).toBe("");
  });
});
