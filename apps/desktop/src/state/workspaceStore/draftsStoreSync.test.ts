import { describe, expect, it } from "vitest";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { projectServerDrafts } from "./composerSlice.ts";
import { createDraftsStore } from "@opensecond/client-sync/draftsStore";

describe("Desktop composerSlice draftsStore integration", () => {
  it("projects per-server drafts from the shared DraftsStore and isolates server scopes", () => {
    const core = createDraftsStore();
    core.getState().setDraftText("https://hut-a.example", 1, "Alpha draft");
    core.getState().setDraftText("https://hut-b.example", 1, "Beta draft");
    expect(projectServerDrafts(core, "https://hut-a.example")).toEqual({ 1: "Alpha draft" });
    expect(projectServerDrafts(core, "https://hut-b.example")).toEqual({ 1: "Beta draft" });
    expect(projectServerDrafts(core, "https://hut-c.example")).toEqual({});

    core.getState().clearDraft("https://hut-a.example", 1);
    expect(projectServerDrafts(core, "https://hut-a.example")).toEqual({});
    expect(projectServerDrafts(core, "https://hut-b.example")).toEqual({ 1: "Beta draft" });
  });

  it("updates and clears drafts in preview workspace store without regressing empty-string semantics", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    store.getState().setDraft(1, "hello world");
    expect(store.getState().drafts[1]).toBe("hello world");

    const sent = await store.getState().sendMessage(1);
    expect(sent).toBe(true);
    expect(store.getState().drafts[1]).toBe("");
  });
});
