import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetPickerStore } from "@/features/providers/pickerStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { RunOnDeviceDialog } from "./RunOnDeviceDialog.tsx";

afterEach(() => {
  cleanup();
  resetPickerStore();
  resetProvidersStore();
});

describe("Run on device models", () => {
  it("lists the picker's models and shows the chosen one's reasoning choices", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.getState().enablePreviewDemo();
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RunOnDeviceDialog open onOpenChange={() => undefined} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    // Preview Mode's picker page loads on demand.
    await act(() => new Promise((r) => setTimeout(r, 50)));
    const model = screen.getAllByRole("combobox").find((c) => c.textContent?.includes("Device default"))!;
    expect(screen.queryByRole("radiogroup", { name: "Effort" })).not.toBeInTheDocument();
    fireEvent.click(model);
    const list = await screen.findByRole("listbox");
    expect(
      within(list)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["Device default", "Claude Opus 5.5", "Claude Sonnet 5.5", "Claude Haiku 5.5", "Gemini 4 Neon", "Gemini 4 Carbon"]);
    fireEvent.click(within(list).getByRole("option", { name: "Gemini 4 Neon" }));
    const levels = screen.getByRole("radiogroup", { name: "Thinking level" });
    expect(
      within(levels)
        .getAllByRole("radio")
        .map((r) => r.textContent),
    ).toEqual(["Low", "Medium", "High"]);
    expect(within(levels).getByRole("radio", { name: "Medium" })).toHaveAttribute("aria-checked", "true");
  });
});
