import { createClientKernel } from "@opensecond/client-kernel";
import { describe, expect, it } from "vitest";
import { opensecondLink, isSsoCallbackUrl, resolveExtensionAliasRoute, SSO_REDIRECT_URL } from "./opensecondLink";

describe("opensecondLink", () => {
  it("reads the app's own links and delegates tasks extension aliases to ExtensionRoute", () => {
    expect(opensecondLink("opensecond://thread/77")).toEqual({ screen: "Thread", room: 77 });
    expect(opensecondLink("opensecond://task/3744")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.detail",
      title: "Task",
      params: { id: "3744" },
    });
    expect(opensecondLink("opensecond://project/4")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.project_detail",
      title: "Project",
      params: { id: "4" },
    });
    expect(opensecondLink("opensecond://waiting")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.needs_you",
      title: "Waiting",
    });
    expect(opensecondLink("opensecond://tasks")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.list",
      title: "Tasks",
    });
    expect(opensecondLink("opensecond://issues")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.issues_board",
      title: "Issues",
    });
    expect(opensecondLink("opensecond://projects")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.projects",
      title: "Projects",
    });
    expect(opensecondLink("opensecond://goals")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.goals",
      title: "Goals",
    });
    expect(opensecondLink("opensecond://report")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.weekly_report",
      title: "Weekly report",
    });
    expect(opensecondLink("opensecond://session/r-ab%3A1")).toEqual({ screen: "Session", id: "r-ab:1" });
    expect(opensecondLink("opensecond://browser")).toEqual({ screen: "Browser" });
    expect(opensecondLink("opensecond://approvals")).toEqual({ screen: "Approvals" });
    expect(opensecondLink("opensecond://approval/12")).toEqual({ screen: "Approval", id: 12 });
    expect(opensecondLink("opensecond://diary")).toEqual({ screen: "Diary" });
    expect(opensecondLink("opensecond://note")).toEqual({ screen: "QuickNote" });
    expect(opensecondLink("opensecond://note?from=widget")).toEqual({ screen: "QuickNote" });
  });

  it("leaves other links to the system", () => {
    expect(opensecondLink("https://github.com/x")).toBeNull();
    expect(opensecondLink("other://task/1")).toBeNull();
    expect(opensecondLink("opensecond://task/")).toBeNull();
    expect(opensecondLink("opensecond://party")).toBeNull();
    expect(opensecondLink("opensecond://party/7")).toBeNull();
    expect(opensecondLink("opensecond://approval")).toBeNull();
    expect(opensecondLink("opensecond://approvalsfoo")).toBeNull();
    expect(opensecondLink("opensecond://approvals/7")).toBeNull();
    expect(opensecondLink("opensecond://diary/3")).toBeNull();
    expect(opensecondLink("opensecond://notes")).toBeNull();
    expect(opensecondLink("opensecond://note/3")).toBeNull();
    expect(opensecondLink("opensecond://taskx/7")).toBeNull();
    expect(opensecondLink("opensecond://sso-callback?rotating_token_nonce=abc")).toBeNull();
    expect(opensecondLink("opensecond://pair?code=1234")).toBeNull();
    expect(opensecondLink("opensecond://approvals?from=slack")).toEqual({ screen: "Approvals" });
  });

  it("recognizes OAuth SSO callback links without matching pairing or screen links", () => {
    expect(SSO_REDIRECT_URL).toBe("opensecond://sso-callback");
    expect(isSsoCallbackUrl("opensecond://sso-callback")).toBe(true);
    expect(isSsoCallbackUrl("opensecond://sso-callback?rotating_token_nonce=abc#fragment")).toBe(true);
    expect(isSsoCallbackUrl("opensecond://sso-callback/done")).toBe(true);
    expect(isSsoCallbackUrl("opensecond://sso-callback-other")).toBe(false);
    expect(isSsoCallbackUrl("opensecond://pair?code=1234")).toBe(false);
    expect(isSsoCallbackUrl("opensecond://task/1")).toBe(false);
    expect(isSsoCallbackUrl("https://opensecond.ai/pair#id=a&code=b")).toBe(false);
  });

  it("delegates unmatched app links to registered extension route aliases via ExtensionRoute", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin({
      manifest: {
        id: "tracker",
        name: "Tracker",
        version: "0.1.0",
        description: "Test route alias plugin",
        platforms: ["mobile"],
        capabilities: ["routes"],
        routes: [
          { routeId: "TrackerOverview", title: "Tracker", aliases: ["tracker"] },
          { routeId: "TrackerItem", title: "Tracker Item", aliases: ["tracker/:itemId"] },
        ],
      },
    });

    expect(opensecondLink("opensecond://tracker", kernel)).toEqual({
      screen: "ExtensionRoute",
      routeId: "TrackerOverview",
      title: "Tracker",
    });
    expect(opensecondLink("opensecond://tracker/item-42?ref=push", kernel)).toEqual({
      screen: "ExtensionRoute",
      routeId: "TrackerItem",
      title: "Tracker Item",
      params: { itemId: "item-42" },
    });
    expect(resolveExtensionAliasRoute("/tracker/abc%20123", kernel)).toEqual({
      routeId: "TrackerItem",
      title: "Tracker Item",
      params: { itemId: "abc 123" },
    });
    // Built-in routes, SSO callbacks, and pairing links stay unaffected.
    expect(opensecondLink("opensecond://thread/77", kernel)).toEqual({ screen: "Thread", room: 77 });
    expect(opensecondLink("opensecond://sso-callback?code=1", kernel)).toBeNull();
    expect(opensecondLink("opensecond://pair?code=1234", kernel)).toBeNull();

    // Disabling the plugin stops alias resolution cleanly.
    kernel.disablePlugin("tracker");
    expect(opensecondLink("opensecond://tracker/item-42", kernel)).toBeNull();
  });
});
