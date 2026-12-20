import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { IntakePrivacyConfig } from "@/api/types.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  EMPTY_INTAKE_PRIVACY,
  connectionSourceKeys,
  isSourceLocalOnly,
  normalizeIntakePrivacy,
  withRoomLocalOnly,
  withSourceLocalOnly,
} from "./intakePrivacy.ts";
import { LocalOnlyCard } from "./LocalOnlyCard.tsx";
import { resetIntakePrivacyStores } from "./useIntakePrivacy.ts";

function config(extra: Partial<IntakePrivacyConfig> = {}): IntakePrivacyConfig {
  return { ...EMPTY_INTAKE_PRIVACY, ...extra };
}

function renderCard(client: Partial<OpenSecondApiClient> | null, connectionMode: "live" | "preview" = "live") {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({ connectionMode, getClient: () => client as unknown as OpenSecondApiClient });
  render(
    <WorkspaceStoreProvider value={store}>
      <LocalOnlyCard />
    </WorkspaceStoreProvider>,
  );
  return store;
}

afterEach(() => {
  cleanup();
  resetIntakePrivacyStores();
});

describe("intake privacy rules", () => {
  it("matches sources trimmed and lower-case, like the server", () => {
    const c = config({ localOnlySources: [" WhatsApp "] });
    expect(isSourceLocalOnly(c, "whatsapp")).toBe(true);
    expect(isSourceLocalOnly(c, ["gmail", "gmail:home"])).toBe(false);
  });

  it("turning a source off clears every spelling of it", () => {
    const on = withSourceLocalOnly(config({ localOnlySources: ["WhatsApp", "imessage"] }), "whatsapp", true);
    expect(on.localOnlySources).toEqual(["imessage", "whatsapp"]);
    const off = withSourceLocalOnly(config({ localOnlySources: ["WhatsApp", "whatsapp", "imessage"] }), "whatsapp", false);
    expect(off.localOnlySources).toEqual(["imessage"]);
  });

  it("keeps rooms unique and sorted", () => {
    const c = withRoomLocalOnly(withRoomLocalOnly(config({ localOnlyRooms: [9] }), 3, true), 9, true);
    expect(c.localOnlyRooms).toEqual([3, 9]);
    expect(withRoomLocalOnly(c, 3, false).localOnlyRooms).toEqual([9]);
  });

  it("fills a partial or malformed reply", () => {
    const c = normalizeIntakePrivacy({
      localOnlySources: ["slack", 4 as unknown as string],
      chatRoomOverrides: { a: 2, b: "x" as unknown as number },
    });
    expect(c).toEqual({ ...EMPTY_INTAKE_PRIVACY, localOnlySources: ["slack"], chatRoomOverrides: { a: 2 } });
    expect(normalizeIntakePrivacy(null)).toEqual(EMPTY_INTAKE_PRIVACY);
  });

  it("names a connection by its connector and its account", () => {
    expect(connectionSourceKeys("Gmail", "Home")).toEqual(["gmail", "gmail:home"]);
    expect(connectionSourceKeys("whatsapp")).toEqual(["whatsapp"]);
  });
});

describe("LocalOnlyCard", () => {
  it("reads the server's list and saves a switch", async () => {
    const getIntakePrivacy = vi.fn().mockResolvedValue(config({ localOnlySources: ["whatsapp"] }));
    const setIntakePrivacy = vi.fn().mockImplementation((next: IntakePrivacyConfig) => Promise.resolve(next));
    renderCard({ getIntakePrivacy, setIntakePrivacy });

    const whatsapp = await screen.findByRole("switch", { name: "Keep WhatsApp on this computer" });
    await waitFor(() => expect(whatsapp).toHaveAttribute("aria-checked", "true"));
    const imessage = screen.getByRole("switch", { name: "Keep iMessage on this computer" });
    expect(imessage).toHaveAttribute("aria-checked", "false");

    fireEvent.click(imessage);
    await waitFor(() =>
      expect(setIntakePrivacy).toHaveBeenCalledWith(expect.objectContaining({ localOnlySources: ["imessage", "whatsapp"] })),
    );
    await waitFor(() => expect(imessage).toHaveAttribute("aria-checked", "true"));
  });

  it("puts the switch back when the save fails", async () => {
    const getIntakePrivacy = vi.fn().mockResolvedValue(config());
    const setIntakePrivacy = vi.fn().mockRejectedValue(new Error("Server said no"));
    renderCard({ getIntakePrivacy, setIntakePrivacy });

    const whatsapp = await screen.findByRole("switch", { name: "Keep WhatsApp on this computer" });
    await waitFor(() => expect(getIntakePrivacy).toHaveBeenCalled());
    fireEvent.click(whatsapp);
    await waitFor(() => expect(setIntakePrivacy).toHaveBeenCalled());
    await waitFor(() => expect(whatsapp).toHaveAttribute("aria-checked", "false"));
    expect(screen.getByTestId("local-only-status")).toHaveTextContent("Server said no");
  });

  it("says plainly when the server is a release behind", async () => {
    renderCard({ getIntakePrivacy: vi.fn().mockRejectedValue(new ApiError(404, "Not found")), setIntakePrivacy: vi.fn() });
    expect(await screen.findByTestId("local-only-status")).toHaveTextContent("Update OpenSecond on your server");
    expect(screen.getByRole("switch", { name: "Keep WhatsApp on this computer" })).toBeDisabled();
  });

  it("works in the browser demo without a server, personal messages on", async () => {
    renderCard(null, "preview");
    const whatsapp = screen.getByRole("switch", { name: "Keep WhatsApp on this computer" });
    expect(whatsapp).toHaveAttribute("aria-checked", "true");
    fireEvent.click(whatsapp);
    await waitFor(() => expect(whatsapp).toHaveAttribute("aria-checked", "false"));
  });

  it("lists connected apps and anything already kept local", async () => {
    const getIntakePrivacy = vi.fn().mockResolvedValue(config({ localOnlySources: ["gmail:home"] }));
    const store = renderCard({ getIntakePrivacy, setIntakePrivacy: vi.fn() });
    store.setState({
      connectionsCache: [
        {
          id: "slack:1",
          kind: "app",
          connector: "slack",
          label: "Slack",
          spaces: [],
          state: "connected",
          auth: "ok",
          groups: [],
          actionsThisWeek: 0,
        },
        {
          id: "claude",
          kind: "ai",
          connector: "claude",
          label: "Claude",
          spaces: [],
          state: "connected",
          auth: "ok",
          groups: [],
          actionsThisWeek: 0,
        },
      ] as never,
    });
    expect(await screen.findByRole("switch", { name: "Keep Slack on this computer" })).toBeInTheDocument();
    expect(await screen.findByRole("switch", { name: "Keep Gmail · home on this computer" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("switch", { name: "Keep Claude on this computer" })).not.toBeInTheDocument();
  });
});
