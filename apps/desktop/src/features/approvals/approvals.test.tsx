import fs from "node:fs";
import path from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { PREVIEW_APPROVALS } from "@/features/phase3Data.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ApprovalDetailPanel } from "./ApprovalDetailPanel.tsx";
import { ApprovalsPage } from "./ApprovalsPage.tsx";

afterEach(() => {
  cleanup();
});

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const result = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

describe("ApprovalDetailPanel & ApprovalsPage", () => {
  it("renders verbatim payload text, file sizes with SHA-256 checksums, payment amounts, and supports Approve/Reject", async () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    const onWithdraw = vi.fn().mockResolvedValue(undefined);

    const paymentApproval = PREVIEW_APPROVALS[1]!;
    const sendApproval = PREVIEW_APPROVALS[0]!;

    const { rerender } = renderWithProviders(<ApprovalDetailPanel approval={sendApproval} onDecide={onDecide} onWithdraw={onWithdraw} />);

    expect(screen.getByTestId("approval-verbatim-text")).toHaveTextContent("OpenSecond Desktop Electron v0.2.0");
    expect(screen.getByTestId("approval-file-0")).toHaveTextContent("opensecond-desktop-0.2.0-arm64.dmg");
    expect(screen.getByTestId("approval-file-0")).toHaveTextContent("sha256:");

    fireEvent.click(screen.getByRole("button", { name: /Approve payload/i }));
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("approve", undefined));

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={createWorkspaceStore({ demoMode: null })}>
            <ApprovalDetailPanel approval={paymentApproval} onDecide={onDecide} onWithdraw={onWithdraw} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("approval-amount-banner")).toHaveTextContent("$149.00");

    // Keyboard shortcut 'R' triggers reject when not editing an input
    fireEvent.keyDown(window, { key: "r" });
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("reject", undefined));
  });

  it("groups pending approvals by agent and updates counts optimistically on Approve", async () => {
    renderWithProviders(<ApprovalsPage />);

    expect(screen.getByTestId("approval-row-401")).toBeInTheDocument();
    expect(screen.getByTestId("approval-row-402")).toBeInTheDocument();

    // Select payment approval #402 and approve it
    fireEvent.click(screen.getByTestId("approval-row-402"));
    expect(screen.getByTestId("approval-detail-panel-402")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Approve payload/i }));
    await waitFor(() => {
      expect(screen.queryByTestId("approval-row-402")).not.toBeInTheDocument();
    });

    // Switch tab to Approved and see #402
    fireEvent.click(screen.getByRole("tab", { name: /Approved/i }));
    expect(screen.getByTestId("approval-row-402")).toBeInTheDocument();
  });

  it("uses calm plain-language copy without checksums jargon in empty state", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      state: {
        ...baseState,
        approvals: [],
      },
    });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ApprovalsPage />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByText("Select an approval to inspect")).toBeInTheDocument();
    expect(screen.queryByText(/checksums/i)).not.toBeInTheDocument();
  });

  it("renders unified capability-gate metadata, fixed-core notice, and matched connection spaces", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      spaces: [
        { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
        { id: 2, name: "Engineering", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
      ],
      connectionsCache: [
        {
          id: "github:work",
          kind: "app",
          connector: "github",
          label: "Work GitHub",
          spaces: [2],
          state: "connected",
          auth: "ok",
          groups: [{ id: "write", label: "Write", policy: "ask", defaultPolicy: "ask", fixedCore: false }],
          actionsThisWeek: 5,
        },
      ],
    });
    renderWithProviders(
      <ApprovalDetailPanel
        approval={{
          ...PREVIEW_APPROVALS[0]!,
          kind: "payment",
          target: "github:work",
          amountCents: 2500,
          amountCurrency: "USD",
        }}
        connections={store.getState().connectionsCache}
        spaces={store.getState().spaces}
        onDecide={vi.fn()}
        onWithdraw={vi.fn()}
      />,
      store,
    );
    const gate = screen.getByTestId("approval-capability-gate");
    expect(gate).toHaveTextContent("Fixed-core gate");
    expect(gate).toHaveTextContent("Work GitHub");
    expect(gate).toHaveTextContent("Engineering");
    expect(gate).toHaveTextContent("standing allow is blocked");
  });
});

describe("Phase 3 token compliance", () => {
  it("contains zero hardcoded hex color literals in Phase 3 .tsx files", () => {
    const featuresRoot = path.resolve(import.meta.dirname, "..");
    const targetDirs = [
      path.join(featuresRoot, "needsYou"),
      path.join(featuresRoot, "tasks"),
      path.join(featuresRoot, "sessions"),
      path.join(featuresRoot, "approvals"),
    ];
    const extraFiles = [path.join(featuresRoot, "phase3Routes.tsx")];
    const hexRegex = /#[0-9a-fA-F]{3,8}\b/g;

    const filesToCheck: string[] = [...extraFiles];
    for (const dir of targetDirs) {
      for (const entry of fs.readdirSync(dir)) {
        if (entry.endsWith(".tsx") && !entry.endsWith(".test.tsx")) {
          filesToCheck.push(path.join(dir, entry));
        }
      }
    }

    for (const filePath of filesToCheck) {
      const content = fs.readFileSync(filePath, "utf8");
      // Ignore harmless test/anchor fragments or verify pure TS/CSS literals aren't colors
      const matches = content.match(hexRegex);
      expect(matches, `Unexpected hardcoded hex literal in ${path.basename(filePath)}: ${String(matches)}`).toBeNull();
    }
  });
});
