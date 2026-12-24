import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ProviderPreferences } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetPickerStore } from "@/features/providers/pickerStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { previewProvidersPage } from "@/state/previewProviders.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import EmberModelCard from "./EmberModelCard.tsx";

afterEach(() => {
  cleanup();
  resetPickerStore();
  resetProvidersStore();
});

function renderCard(prefs: ProviderPreferences) {
  const saved: ProviderPreferences[] = [];
  const client = {
    getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
    getProviderPreferences: vi.fn().mockResolvedValue(prefs),
    saveProviderPreferences: vi.fn((p: ProviderPreferences) => {
      saved.push(p);
      return Promise.resolve(p);
    }),
  };
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({ connectionMode: "live", getClient: () => client as unknown as OpenSecondApiClient });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <EmberModelCard />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { client, saved };
}

describe("Settings › Your ember's model", () => {
  it("shows the default model and sets another, keeping the other preferences", async () => {
    const favorites = [{ instanceId: "acp", model: "gemini-4-neon" }];
    const { saved } = renderCard({
      favorites,
      modelOrder: {},
      hiddenModels: [],
      defaultChat: { instanceId: "primary", model: "claude-opus-5-5", options: [] },
    });
    const card = await screen.findByTestId("settings-ember-model");
    expect(card).toHaveTextContent("Assistant's model");
    const trigger = await screen.findByRole("combobox", { name: "Model for every channel" });
    await waitFor(() => expect(trigger).toHaveTextContent("Claude Opus 5.5 · Personal Claude"));
    fireEvent.click(trigger);
    fireEvent.click(await screen.findByRole("option", { name: "Gemini 4 Neon · Gemini (agy)" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual(
      expect.objectContaining({ favorites, defaultChat: { instanceId: "acp", model: "gemini-4-neon", options: [] } }),
    );
  });

  it("goes back to the server's first model", async () => {
    const { saved } = renderCard({
      favorites: [],
      defaultChat: { instanceId: "acp", model: "gemini-4-neon", options: [] },
    });
    const trigger = await screen.findByRole("combobox", { name: "Model for every channel" });
    await waitFor(() => expect(trigger).toHaveTextContent("Gemini 4 Neon · Gemini (agy)"));
    fireEvent.click(trigger);
    fireEvent.click(await screen.findByRole("option", { name: "The server's first model" }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]?.defaultChat).toBeNull();
  });
});
