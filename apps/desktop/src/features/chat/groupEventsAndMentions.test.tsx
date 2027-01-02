import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, GroupMemberMutationResponse, MentionCandidatesResponse } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { buildRows } from "./eventRows.ts";
import { GroupEventPill } from "./GroupEventPill.tsx";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  resetDesktopKernelForTests();
});

describe("Desktop W13.4 GroupEvent pills and live @mention-to-add", () => {
  it("keeps group_event messages standalone outside EventBatch and renders centered pills without bubble chrome", () => {
    const ge: ChatMsg = {
      id: 50,
      mine: false,
      event: true,
      text: "You added Eli as Guest · sees messages from now on",
      time: "10:00",
      at: "2026-12-24T10:00:00Z",
      blocks: [
        {
          kind: "group_event",
          payload: {
            kind: "member_added",
            text: "You added Eli as Guest · sees messages from now on",
            agentId: "eli",
            agentName: "Eli",
            isGuest: true,
            mode: "listen",
            sharePastMessages: false,
          },
        },
      ],
    };
    const e1: ChatMsg = { id: 49, mine: false, event: true, text: "- [checkin] am", time: "09:59", at: "2026-12-24T09:59:00Z" };
    const e2: ChatMsg = { id: 51, mine: false, event: true, text: "- [note] pm", time: "10:01", at: "2026-12-24T10:01:00Z" };

    expect(buildRows([e1, ge, e2]).map((r) => r.kind)).toEqual(["events", "groupEvent", "events"]);

    render(
      <ThemeProvider>
        <GroupEventPill block={{ kind: "mode_changed", text: "Sam switched to @only" }} />
      </ThemeProvider>,
    );
    const pill = screen.getByTestId("group-event-pill");
    expect(pill).toHaveTextContent("Sam switched to @only");
    expect(pill).not.toHaveTextContent("noticed");
  });

  it("queries /mention-candidates in live group mode and 1-tap adds with Smart + guest history defaults", async () => {
    const candidates: MentionCandidatesResponse = {
      room: 2,
      spaceId: 2,
      spaceName: "Product",
      inGroup: [
        {
          agentId: "maya",
          name: "Maya",
          role: "Chief of Staff",
          availabilityStatus: "active",
          homeSpaceId: 2,
          homeSpaceName: "Product",
          isCrossSpaceGuest: false,
          isLead: true,
          mode: "listen",
          principalKind: "internal_specialist",
          defaultSharePastMessages: true,
        },
      ],
      canAdd: [
        {
          agentId: "dana",
          name: "Dana",
          role: "Finance Ops",
          availabilityStatus: "active",
          homeSpaceId: 3,
          homeSpaceName: "Operations",
          isCrossSpaceGuest: true,
          isLead: false,
          mode: "listen",
          principalKind: "internal_specialist",
          defaultSharePastMessages: false,
        },
      ],
    };
    const addGroupMembers = vi.fn().mockResolvedValue({
      events: [],
      group: {
        room: 2,
        name: "Desktop Shell",
        spaceId: 2,
        spaceName: "Product",
        visibility: "private",
        kind: "ongoing",
        archived: false,
        starred: false,
        muted: false,
        memberCount: 2,
        agentCount: 1,
        guestCount: 1,
        counts: { threads: 0, appsTools: 0, media: 0, pinned: 0 },
        notifications: {
          room: 2,
          notifications: { mode: "all", priority: "normal", sound: "ember", preview: "full" },
          effectiveMode: "all",
          updatedAt: "2026-12-24T00:00:00Z",
        },
        members: [],
      },
    } satisfies GroupMemberMutationResponse);
    const getMentionCandidates = vi.fn().mockResolvedValue(candidates);

    const store = createWorkspaceStore({ demoMode: "preview" });
    const mockClient = { getMentionCandidates, addGroupMembers } as unknown as OpenSecondApiClient;
    store.setState({
      connectionMode: "live",
      getClient: () => mockClient,
    });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <Composer roomId={2} roomName="Desktop Shell" isWorking={false} voiceSupported={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const input = screen.getByLabelText<HTMLTextAreaElement>("Message Desktop Shell");
    fireEvent.change(input, { target: { value: "@da", selectionStart: 3 } });

    await waitFor(() => expect(getMentionCandidates).toHaveBeenCalledWith(2, "da", expect.any(AbortSignal)));
    const popup = await screen.findByTestId("mention-typeahead");
    expect(within(popup).getByTestId("mention-group-in")).toHaveTextContent("In this group");
    expect(within(popup).getByTestId("mention-group-add")).toHaveTextContent("Add to group");
    expect(popup).toHaveTextContent("Guest");
    expect(popup).toHaveTextContent("+ Add");

    fireEvent.click(within(popup).getByTestId("mention-option-add-dana"));
    await waitFor(() =>
      expect(addGroupMembers).toHaveBeenCalledWith(2, {
        agentId: "dana",
        mode: "listen",
        sharePastMessages: false,
      }),
    );
    expect(store.getState().drafts[2]).toBe("@Dana ");
    await waitFor(() => expect(screen.getByTestId("composer-inline-mention")).toHaveTextContent("@Dana"));
    expect(screen.queryByTestId("composer-mention-chips")).not.toBeInTheDocument();
    expect(screen.queryByTestId("composer-mention-chip")).not.toBeInTheDocument();
  });
});
