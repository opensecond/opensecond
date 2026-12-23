import type { StoreApi } from "zustand";
import type { ChatMsg } from "@/api/types.ts";
import type { WorkspaceState } from "@/state/workspaceStore.ts";
import type { SecondOpinionBlock } from "./SecondOpinionBlock.tsx";

/** W4.3 in the browser preview (`?demo=1`): Home & Reno with the Lead's answer, Scout's second opinion and an @Guard. */
export function multiAgentDemoMessages(): ChatMsg[] {
  const opinion: SecondOpinionBlock = {
    teammate: { id: "scout", name: "Scout" },
    askedBy: "you",
    text: "I\u2019d wait a day. Dana\u2019s quote leaves out permits, about **$1,200** more in Toronto. Ask for that in writing before you confirm.",
  };
  return [
    {
      id: 9501,
      mine: true,
      time: "9:13 AM",
      at: "2026-12-03T09:13:00Z",
      text: "Dana can start the Toronto studio fit-out on Jan 4 if I confirm today. Should I book them?",
    },
    {
      id: 9502,
      mine: false,
      time: "9:14 AM",
      at: "2026-12-03T09:14:00Z",
      text: "If the start date matters most, yes. Confirm by email so Jan 4 is in writing, and ask Dana to list exactly what\u2019s included.",
      blocks: [{ kind: "second_opinion", payload: opinion }],
    },
    {
      id: 9503,
      mine: true,
      time: "9:16 AM",
      at: "2026-12-03T09:16:00Z",
      text: "@Guard is the electrical in Dana\u2019s quote up to code?",
    },
  ];
}

/** Puts the W4.3 conversation in its room once, when the room is still empty. */
export function seedMultiAgentDemo(store: StoreApi<WorkspaceState>, roomId: number): void {
  if ((store.getState().roomMessages[roomId] ?? []).length > 0) return;
  store.getState().appendRoomMessages(roomId, multiAgentDemoMessages());
}
