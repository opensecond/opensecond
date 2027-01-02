import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { AGENTS_PLUGIN_ID } from "@/plugins/agents/agentsRouteIds.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { notifyDesktopKernelChange } from "@/plugins/kernelRef.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageBlocks } from "./MessageBlocks.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
});

async function renderWithStore(node: React.ReactNode, enableAgents = true) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  const base = store.getState().state!;
  store.setState({ state: { ...base, emberName: { name: "OpenSecond", custom: false, at: null } } });
  const kernel = resetDesktopKernelForTests({ services: { store } });
  if (enableAgents) {
    kernel.enablePlugin(AGENTS_PLUGIN_ID);
    await kernel.activatePlugin(AGENTS_PLUGIN_ID);
    notifyDesktopKernelChange();
  }
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

function roomAgents(store: ReturnType<typeof createWorkspaceStore>) {
  return (store.getState().state?.rooms ?? []).find((r) => r.id === 2)?.agents?.length ?? 0;
}

const composer = <Composer roomId={2} roomName="Desktop Shell" isWorking={false} voiceSupported={false} />;
const input = () => screen.getByLabelText<HTMLTextAreaElement>("Message Desktop Shell");

describe("several teammates in one chat (W4.3)", () => {
  it("hides @ mention chrome cleanly on Minimal Core when agents plugin is disabled", async () => {
    await renderWithStore(composer, false);
    expect(input()).toHaveAttribute("placeholder", "Message Desktop Shell");
    expect(screen.queryByTestId("composer-mention")).not.toBeInTheDocument();
  });

  it("invites you to bring someone in without a To: picker when agents plugin is enabled", async () => {
    await renderWithStore(composer, true);
    expect(input()).toHaveAttribute("placeholder", "Message Desktop Shell · type @ to bring someone in");
    expect(screen.queryByTestId("composer-to")).not.toBeInTheDocument();

    const plus = screen.getByLabelText("Attach files");
    const grid = screen.getByTestId("composer-templates");
    const at = screen.getByTestId("composer-mention");
    const mic = screen.getByLabelText("Dictate");
    const send = screen.getByTestId("send-message-button");
    expect(plus.compareDocumentPosition(grid) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(grid.compareDocumentPosition(at) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(at.compareDocumentPosition(mic) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(mic.compareDocumentPosition(send) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("the @ button starts a mention when agents plugin is enabled", async () => {
    await renderWithStore(composer, true);
    fireEvent.click(screen.getByTestId("composer-mention"));
    expect(input().value).toBe("@");
    await waitFor(() => expect(screen.getByTestId("mention-typeahead")).toBeInTheDocument());
  });

  it("asks in line before an outside teammate joins; Just this once keeps the chat as it is", async () => {
    const store = await renderWithStore(composer, true);
    const before = roomAgents(store);
    fireEvent.change(input(), { target: { value: "@Proo", selectionStart: 5 } });
    expect(within(screen.getByTestId("mention-typeahead")).getByTestId("mention-option-o-proof")).toHaveTextContent("Proof");
    fireEvent.keyDown(input(), { key: "Enter" });
    const ask = screen.getByTestId("mention-add-agent");
    expect(ask).toHaveAccessibleName("Add Proof to #Desktop Shell?");
    expect(within(ask).getByTestId("mention-add-agent-confirm")).toHaveTextContent("Yes, add Proof");
    fireEvent.click(within(ask).getByTestId("mention-add-agent-once"));
    expect(screen.queryByTestId("mention-add-agent")).not.toBeInTheDocument();
    expect(store.getState().drafts[2]).toBe("@Proof ");
    expect(roomAgents(store)).toBe(before);
  });

  it("shows a second_opinion block via ClientKernel when agents plugin is enabled", async () => {
    const store = await renderWithStore(
      <MessageBlocks
        roomId={2}
        blocks={[
          {
            kind: "second_opinion",
            payload: { teammate: { id: "scout", name: "Scout" }, askedBy: "you", text: "Budget **$1,200** more." },
          },
        ]}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
      true,
    );
    const send = vi.fn<(roomId: number, text: string) => Promise<boolean>>(() => Promise.resolve(true));
    act(() => store.setState({ sendPrompt: send }));
    expect(screen.getByTestId("second-opinion")).toHaveTextContent("$1,200");
    fireEvent.click(screen.getByTestId("second-opinion-teammate"));
    expect(send).toHaveBeenCalledWith(2, "Let\u2019s go with Scout\u2019s view.");
    fireEvent.click(screen.getByTestId("second-opinion-toggle"));
    expect(screen.getByTestId("second-opinion-toggle")).toHaveAttribute("aria-expanded", "false");
  });
});
