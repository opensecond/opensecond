import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";
import { chatTarget, resolveChatBack } from "./openChat";

// The stack router the app's native stack runs, as @react-navigation/native resolves it.
const app = createRequire(import.meta.url);
const routersPath = createRequire(app.resolve("@react-navigation/native")).resolve("@react-navigation/routers");
// Typed through the native package, which re-exports the routers it runs.
type Router = Pick<typeof import("@react-navigation/native"), "StackActions" | "StackRouter" | "CommonActions">;
const { StackActions, StackRouter, CommonActions } = (await import(pathToFileURL(routersPath).href)) as Router;

const routeNames = ["Tabs", "Chat", "Rooms", "Task", "Settings", "TeamDrawer", "AgentDetail"];
const router = StackRouter({});
const options = { routeNames, routeParamList: {}, routeGetIdList: {} };
const stack = (...routes: (string | { name: string; params?: Record<string, unknown> })[]) =>
  router.getRehydratedState(
    {
      routes: routes.map((r, i) => (typeof r === "string" ? { name: r, key: `${r}-${i}` } : { ...r, key: `${r.name}-${i}` })),
      index: routes.length - 1,
    },
    options,
  );

describe("opening a room on the root stack", () => {
  it("pushes Chat above Tabs when navigating from Home", () => {
    const next = router.getStateForAction(stack("Tabs"), CommonActions.navigate(...chatTarget({ room: 7 })), options);
    expect(next?.index).toBe(1);
    expect(next?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(next?.routes[1]?.params).toEqual({ room: 7 });
  });

  it("closes Rooms and opens Chat above Tabs when no Chat is mounted yet", () => {
    const next = router.getStateForAction(stack("Tabs", "Rooms"), StackActions.popTo(...chatTarget({ room: 7 })), options);
    expect(next?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(next?.routes[1]?.params).toEqual({ room: 7 });
  });

  it("closes Rooms and updates the existing Chat route in place", () => {
    const next = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 2 } }, "Rooms"),
      StackActions.popTo(...chatTarget({ room: 7 })),
      options,
    );
    expect(next?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(next?.routes[1]).toMatchObject({ key: "Chat-1", params: { room: 7 } });
  });

  it("closes a task when its Talk opens Chat with a draft", () => {
    const withoutChat = router.getStateForAction(
      stack("Tabs", "Task"),
      StackActions.popTo(...chatTarget({ room: 3, draft: "About" })),
      options,
    );
    expect(withoutChat?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(withoutChat?.routes[1]?.params).toEqual({ room: 3, draft: "About" });

    const withChat = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 2 } }, "Task"),
      StackActions.popTo(...chatTarget({ room: 3, draft: "About" })),
      options,
    );
    expect(withChat?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(withChat?.routes[1]).toMatchObject({ key: "Chat-1", params: { room: 3, draft: "About" } });
  });

  it("closes AgentDetail and delivers the draft and teammateContext to Chat when asking Chief of Staff to adjust", () => {
    const ctx = { kind: "adjust" as const, agentId: "scout", agentName: "Scout", spaceName: "Personal" };
    const withoutChat = router.getStateForAction(
      stack("Tabs", "TeamDrawer", "AgentDetail"),
      StackActions.popTo(...chatTarget({ room: 1, draft: "Adjust Scout: ", teammateContext: ctx })),
      options,
    );
    expect(withoutChat?.routes.at(-1)).toMatchObject({
      name: "Chat",
      params: { room: 1, draft: "Adjust Scout: ", teammateContext: ctx },
    });

    const withChat = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 2 } }, "TeamDrawer", "AgentDetail"),
      StackActions.popTo(...chatTarget({ room: 1, draft: "Adjust Scout: ", teammateContext: ctx })),
      options,
    );
    expect(withChat?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(withChat?.routes[1]).toMatchObject({ key: "Chat-1", params: { room: 1, draft: "Adjust Scout: ", teammateContext: ctx } });
  });

  it("pushes a thread Chat above its parent Chat and pops back step by step", () => {
    const pushed = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 2 } }),
      StackActions.push("Chat", { room: 40 }),
      options,
    );
    expect(pushed?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat", "Chat"]);
    expect(pushed?.routes[2]?.params).toEqual({ room: 40 });

    const backToParent = router.getStateForAction(router.getRehydratedState(pushed!, options), StackActions.pop(1), options);
    expect(backToParent?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(backToParent?.routes[1]?.params).toEqual({ room: 2 });

    const backToTabs = router.getStateForAction(router.getRehydratedState(backToParent!, options), StackActions.pop(1), options);
    expect(backToTabs?.routes.map((r) => r.name)).toEqual(["Tabs"]);
  });

  it("keeps fromTab on the underlying main chat when pushing a thread, and clears it when switching rooms via Rooms", () => {
    const withThread = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 1, fromTab: true } }),
      StackActions.push("Chat", { room: 40 }),
      options,
    );
    expect(withThread?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat", "Chat"]);
    expect(withThread?.routes[1]?.params).toEqual({ room: 1, fromTab: true });
    expect(withThread?.routes[2]?.params).toEqual({ room: 40 });
    expect(withThread?.routes[2]?.params).not.toHaveProperty("fromTab");

    const switched = router.getStateForAction(
      stack("Tabs", { name: "Chat", params: { room: 1, fromTab: true } }, "Rooms"),
      StackActions.popTo(...chatTarget({ room: 7 })),
      options,
    );
    expect(switched?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(switched?.routes[1]?.params).toEqual({ room: 7 });
    expect(switched?.routes[1]?.params).not.toHaveProperty("fromTab");
  });

  it("is what navigate from Rooms got wrong: it pushes another Chat over the sheet", () => {
    const pushed = router.getStateForAction(stack("Tabs", "Rooms"), CommonActions.navigate(...chatTarget({ room: 7 })), options);
    expect(pushed?.routes.map((r) => r.name)).toEqual(["Tabs", "Rooms", "Chat"]);
  });
});

describe("resolveChatBack", () => {
  it("pops a regular room when the stack can go back, else navigates Home", () => {
    expect(resolveChatBack({ threadParent: null, canGoBack: true, previousRoute: { name: "Tabs" } })).toEqual({ kind: "goBack" });
    expect(resolveChatBack({ threadParent: null, canGoBack: false })).toEqual({ kind: "home" });
  });

  it("pops a thread directly when the previous stack route is its parent room", () => {
    expect(
      resolveChatBack({
        threadParent: 2,
        canGoBack: true,
        previousRoute: { name: "Chat", params: { room: 2 } },
      }),
    ).toEqual({ kind: "goBack", parentRoom: 2 });
  });

  it("opens the parent room explicitly when the thread was deep-linked over Tabs or another room", () => {
    expect(resolveChatBack({ threadParent: 2, canGoBack: true, previousRoute: { name: "Tabs" } })).toEqual({
      kind: "openRoom",
      room: 2,
    });
    expect(
      resolveChatBack({
        threadParent: 2,
        canGoBack: true,
        previousRoute: { name: "Chat", params: { room: 9 } },
      }),
    ).toEqual({ kind: "openRoom", room: 2 });
  });
});
