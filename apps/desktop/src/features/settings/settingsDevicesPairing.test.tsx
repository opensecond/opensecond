import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SettingsDevicesPane } from "./SettingsDevicesAndHutPanes.tsx";

afterEach(() => {
  cleanup();
});

const STOPPED = {
  available: true,
  running: false,
  url: "http://127.0.0.1:18990",
  port: 18990,
  binaryPath: null,
  dataDir: "~/.local/share/opensecond/server",
  logPath: "~/.local/state/opensecond/server.log",
  keep: { whenClosed: false, atLogin: false },
  error: null,
};

function renderPane(onMintLocalPairCode: () => Promise<string>) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <SettingsDevicesPane
            onStartHut={() => Promise.resolve(STOPPED)}
            onStopHut={() => Promise.resolve(STOPPED)}
            onMintLocalPairCode={onMintLocalPairCode}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Settings › Devices · pairing code", () => {
  it("shows the real error and a Retry when a code can't be made, never a made-up code", async () => {
    const mint = vi
      .fn<() => Promise<string>>()
      .mockRejectedValueOnce(new Error("Local server is not running."))
      .mockResolvedValueOnce("PAIR-7310");
    renderPane(mint);

    fireEvent.click(screen.getByRole("button", { name: /Generate pairing code/i }));

    const error = await screen.findByTestId("pairing-code-error");
    expect(error).toHaveAttribute("role", "alert");
    expect(error).toHaveTextContent("Couldn't make a pairing code: Local server is not running.");
    expect(screen.queryByTestId("pairing-code-value")).not.toBeInTheDocument();
    expect(screen.queryByTestId("qr-matrix-svg")).not.toBeInTheDocument();
    expect(screen.queryByText(/PAIR-4829/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("pairing-code-retry"));

    expect(await screen.findByTestId("pairing-code-value")).toHaveTextContent("PAIR-7310");
    expect(screen.queryByTestId("pairing-code-error")).not.toBeInTheDocument();
    expect(mint).toHaveBeenCalledTimes(2);
  });
});
