import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider } from "@/design-system/index.ts";
import type { PlatformInfo } from "@/shared/ipc.ts";
import { TitleBar } from "./TitleBar.tsx";

afterEach(() => {
  cleanup();
});

const PLATFORM: PlatformInfo = { platform: "linux", arch: "x64", isElectron: true, appVersion: "0.0.0", isMaximized: false };

function renderBar(canGoBack?: boolean) {
  const noop = () => undefined;
  return render(
    <ThemeProvider>
      <TitleBar
        route="workspace"
        onRouteChange={noop}
        {...(canGoBack === undefined ? {} : { canGoBack })}
        platform={PLATFORM}
        onMinimize={noop}
        onToggleMaximize={noop}
        onClose={noop}
      />
    </ThemeProvider>,
  );
}

describe("TitleBar", () => {
  it("shows the back arrow only when there is a workspace to return to", () => {
    renderBar();
    expect(screen.getByRole("button", { name: "Return to workspace" })).toBeInTheDocument();
    cleanup();
    renderBar(false);
    expect(screen.queryByRole("button", { name: "Return to workspace" })).toBeNull();
    expect(screen.getByText("OpenSecond")).toBeInTheDocument();
  });
});
