import { createClientKernel } from "@opensecond/client-kernel";
import { describe, expect, it, vi } from "vitest";
import type { OpenSecondState } from "@/api";

vi.mock("@react-navigation/native", () => ({ useNavigation: vi.fn() }));
vi.mock("react-native", () => ({ Linking: { openURL: vi.fn().mockResolvedValue(undefined) } }));
vi.mock("@/services", () => ({ prefsStore: { getState: () => ({ room: 1, setRoom: vi.fn() }) } }));
vi.mock("@/state/query", () => ({
  queryClient: { getQueryData: () => undefined, getQueriesData: () => [] },
  queryKeys: { state: (r: number) => ["state", r], allStates: ["state"] },
}));

const { openAppLink } = await import("./links");

function makeNav() {
  return {
    navigate: vi.fn(),
    popTo: vi.fn(),
    push: vi.fn(),
  };
}

const state = {
  issues: [{ id: 42, threadRoom: 108 }],
  sessions: [{ id: "r-linked", threadRoom: 204, tasks: [42] }],
  mySessions: [],
  taskThreads: [],
  rooms: [],
} as unknown as OpenSecondState;

describe("openAppLink unified thread routing", () => {
  it("routes opensecond://task/<id> through threadRoom with push: true when entering a different room", () => {
    const nav = makeNav();
    const setRoom = vi.fn();
    openAppLink("opensecond://task/42", nav, { state, currentRoom: 1, setRoom });
    expect(setRoom).toHaveBeenCalledWith(108);
    expect(nav.push).toHaveBeenCalledWith("Chat", { room: 108 });
    expect(nav.navigate).not.toHaveBeenCalled();
  });

  it("falls back to Task screen only when a task has no threadRoom", () => {
    const nav = makeNav();
    const setRoom = vi.fn();
    openAppLink("opensecond://task/999", nav, { state, currentRoom: 1, setRoom });
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("Task", { id: 999 });
  });

  it("routes opensecond://session/<id> to its linked Thread when one exists, else Session fallback", () => {
    const nav = makeNav();
    const setRoom = vi.fn();
    openAppLink("opensecond://session/r-linked", nav, { state, currentRoom: 1, setRoom });
    expect(setRoom).toHaveBeenCalledWith(204);
    expect(nav.push).toHaveBeenCalledWith("Chat", { room: 204 });

    nav.push.mockClear();
    nav.navigate.mockClear();
    setRoom.mockClear();
    openAppLink("opensecond://session/r-unlinked", nav, { state, currentRoom: 1, setRoom });
    expect(nav.navigate).toHaveBeenCalledWith("Session", { id: "r-unlinked" });
  });

  it("routes opensecond://thread/<room> directly to Chat with push: true", () => {
    const nav = makeNav();
    const setRoom = vi.fn();
    openAppLink("opensecond://thread/77", nav, { state, currentRoom: 1, setRoom });
    expect(setRoom).toHaveBeenCalledWith(77);
    expect(nav.push).toHaveBeenCalledWith("Chat", { room: 77 });
  });

  it("delegates unmatched app links to ExtensionRoute when an extension registers a matching route alias", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin({
      manifest: {
        id: "tracker",
        name: "Tracker",
        version: "0.1.0",
        description: "Test route alias plugin",
        platforms: ["mobile"],
        capabilities: ["routes"],
        routes: [{ routeId: "TrackerItem", title: "Tracker Item", aliases: ["tracker/:id"] }],
      },
    });
    const nav = makeNav();
    const setRoom = vi.fn();
    const openExternal = vi.fn();

    openAppLink("opensecond://tracker/42", nav, { state, currentRoom: 1, setRoom, openExternal, kernel });
    expect(nav.navigate).toHaveBeenCalledWith("ExtensionRoute", {
      routeId: "TrackerItem",
      title: "Tracker Item",
      params: { id: "42" },
    });
    expect(openExternal).not.toHaveBeenCalled();

    nav.navigate.mockClear();
    openAppLink("opensecond://unknown/42", nav, { state, currentRoom: 1, setRoom, openExternal, kernel });
    expect(nav.navigate).not.toHaveBeenCalled();
    expect(openExternal).toHaveBeenCalledWith("opensecond://unknown/42");
  });
});
