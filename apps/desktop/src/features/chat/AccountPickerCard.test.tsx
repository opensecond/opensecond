import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { AccountPickerBlock } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { getPreviewMultiAccountSnapshot, resetPreviewMultiAccount } from "@/features/connections/previewMultiAccount.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { MessageBlocks } from "./MessageBlocks.tsx";

const SAMPLE_BLOCK: AccountPickerBlock = {
  requestId: "req-1",
  connector: "gmail",
  connectorLabel: "Gmail",
  question: "Send from which account?",
  summary: 'To: Marco Costa, Costa Renovações · "Can you start on the 12th?"',
  actionVerb: "Send from",
  previewLabel: "Show the email",
  previewBody: "Hi Marco,\n\nCan you start on the 12th instead?",
  projectKey: "Kitchen project",
  projectLabel: "Kitchen",
  options: [
    {
      connectionId: "gmail:personal",
      label: "Personal",
      account: "personal@example.com",
      reason: "The quote came here",
      recommended: true,
    },
    {
      connectionId: "gmail:work",
      label: "Work",
      account: "work@example.com",
      reason: "Last 2 emails were from here",
      recommended: false,
    },
  ],
};

beforeEach(() => {
  resetPreviewMultiAccount();
});

afterEach(() => {
  cleanup();
});

describe("C4 · AccountPickerCard", () => {
  it("toggles email preview, updates CTA on radio change, and remembers default in preview mode", async () => {
    const store = createWorkspaceStore({ demoMode: "account-picker" });
    store.setState({ connectionMode: "preview" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageBlocks
              blocks={[{ kind: "account_picker", payload: SAMPLE_BLOCK }]}
              roomId={1}
              onNavigate={() => undefined}
              onOpenExternal={() => undefined}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("account-picker-confirm")).toHaveTextContent("Send from Personal");
    fireEvent.click(screen.getByTestId("account-picker-preview-toggle"));
    expect(screen.getByTestId("account-picker-preview-body")).toHaveTextContent("Can you start on the 12th instead?");
    fireEvent.click(screen.getByTestId("account-picker-preview-toggle"));
    expect(screen.queryByTestId("account-picker-preview-body")).toBeNull();

    fireEvent.click(screen.getByTestId("account-picker-option-gmail:work"));
    expect(screen.getByTestId("account-picker-confirm")).toHaveTextContent("Send from Work");

    fireEvent.click(screen.getByTestId("account-picker-confirm"));
    expect(await screen.findByTestId("account-picker-resolved")).toHaveTextContent("Send from Work");
    expect(getPreviewMultiAccountSnapshot().routingByConnector.gmail?.projectDefaults?.["Kitchen project"]).toBe("gmail:work");
  });

  it("persists project default via PATCH /api/connections/connectors/{connector}/routing in live mode", async () => {
    const patchConnectorRouting = vi.fn().mockResolvedValue({
      connector: "gmail",
      priorityOrder: ["gmail:personal", "gmail:work"],
      replyUsesOriginal: true,
      projectDefaults: { "Kitchen project": "gmail:work" },
      whenUnsure: "ask",
    });
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      getClient: () => ({ patchConnectorRouting }) as unknown as OpenSecondApiClient,
    });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageBlocks
              blocks={[{ kind: "account_picker", payload: SAMPLE_BLOCK }]}
              roomId={1}
              onNavigate={() => undefined}
              onOpenExternal={() => undefined}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId("account-picker-option-gmail:work"));
    fireEvent.click(screen.getByTestId("account-picker-confirm"));

    await waitFor(() =>
      expect(patchConnectorRouting).toHaveBeenCalledWith("gmail", {
        setProjectDefaults: { "Kitchen project": "gmail:work" },
      }),
    );
    expect(await screen.findByTestId("account-picker-resolved")).toHaveTextContent("Send from Work");
  });

  it("skips routing PATCH when remember checkbox is unchecked", async () => {
    const patchConnectorRouting = vi.fn();
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      getClient: () => ({ patchConnectorRouting }) as unknown as OpenSecondApiClient,
    });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageBlocks
              blocks={[{ kind: "account_picker", payload: SAMPLE_BLOCK }]}
              roomId={1}
              onNavigate={() => undefined}
              onOpenExternal={() => undefined}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId("account-picker-remember"));
    fireEvent.click(screen.getByTestId("account-picker-confirm"));

    expect(await screen.findByTestId("account-picker-resolved")).toHaveTextContent("Send from Personal");
    expect(patchConnectorRouting).not.toHaveBeenCalled();
  });
});
