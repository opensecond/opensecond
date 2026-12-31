import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api";
import { availabilityLabel, defaultJoinOptions, getGroupEventBlock, modeBadgeLabel } from "./groupEvents";
import { buildRows } from "./rows";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel }: Props) {
    const El = tag;
    return (
      <El data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </El>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  ScrollView: box("div"),
  Pressable: box("div"),
  Text: box("span"),
}));

vi.mock("react-native-reanimated", () => ({
  default: { View: box("div") },
  FadeIn: { duration: () => undefined },
  useReducedMotion: () => true,
}));

vi.mock("@/theme", () => ({
  MOTION: { fast: 140 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#FFFFFF",
      surface: "#FFFFFF",
      surfaceL1: "#FBF8F2",
      surfaceL2: "#F4EFE6",
      surfaceL3: "#EAE4DA",
      surfaceRaised: "#F4EFE6",
      borderLight: "#E6E0D6",
      borderDefault: "#D8D1C6",
      text: "#1C1917",
      textSecondary: "#5F5952",
      textTertiary: "#7A736A",
      accent: "#1C1917",
      statusError: "#C4382A",
      statusErrorBg: "#FFF1EE",
      statusErrorText: "#8F2F24",
      statusWarning: "#B86A0A",
      statusWarningBg: "#FFF6E4",
      statusWarningText: "#8A5200",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { md: 12, pill: 999 },
    warm: { glassEdge: "#E6E0D6", sun: "#FFB84D", sunInk: "#1B1712" },
  }),
}));

vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  MENTION_CHIP_PALETTE: {
    lead: { light: { fill: "#FFF6E4", ink: "#8A5200" }, dark: { fill: "#332612", ink: "#FFD085" } },
    coder: { light: { fill: "#EDF7FE", ink: "#15528A" }, dark: { fill: "#132638", ink: "#9DD4FC" } },
    scout: { light: { fill: "#F3EFFD", ink: "#523B91" }, dark: { fill: "#231B3A", ink: "#C9B8FF" } },
    everyday: { light: { fill: "#FFF1EE", ink: "#8F2F24" }, dark: { fill: "#351A17", ink: "#F8B4A8" } },
    guard: { light: { fill: "#ECFBF3", ink: "#145E3E" }, dark: { fill: "#112E22", ink: "#9FE0BB" } },
    human: { light: { fill: "#F4EFE6", ink: "#3F3A34" }, dark: { fill: "#262420", ink: "#E5E0D8" } },
  },
  MentionAvatar: ({ name }: { name: string }) => <span data-avatar={name} />,
  mentionTagColor: () => "#8A5200",
  Text: box("span"),
  castRoleFor: ({ id }: { id: string }) => (id === "maya" ? "lead" : id === "theo" ? "coder" : id === "eli" ? "everyday" : "scout"),
}));

const { GroupEventPill } = await import("./GroupEventPill");
const { MentionList } = await import("./MentionList");

describe("Mobile W13 group events and @mention-to-add", () => {
  it("extracts group_event blocks and never folds them into EventBatch rows", () => {
    const ge: ChatMsg = {
      id: 20,
      mine: false,
      event: true,
      text: "You added Theo · sees this group's history",
      time: "09:40",
      at: "2026-12-24T09:40:00Z",
      blocks: [
        {
          kind: "group_event",
          payload: {
            kind: "member_added",
            text: "You added Theo · sees this group's history",
            agentId: "theo",
            agentName: "Theo",
            mode: "listen",
            sharePastMessages: true,
          },
        },
      ],
    };
    const e1: ChatMsg = { id: 19, mine: false, event: true, text: "- [checkin] am", time: "09:39", at: "2026-12-24T09:39:00Z" };
    const e2: ChatMsg = { id: 21, mine: false, event: true, text: "- [note] pm", time: "09:41", at: "2026-12-24T09:41:00Z" };

    expect(getGroupEventBlock(ge)?.kind).toBe("member_added");
    expect(modeBadgeLabel("active")).toBe("Active");
    expect(modeBadgeLabel("listen")).toBe("Smart");
    expect(modeBadgeLabel("mention")).toBe("@only");
    expect(availabilityLabel("active")).toBe("Available");
    expect(defaultJoinOptions(false)).toEqual({ mode: "listen", sharePastMessages: true });
    expect(defaultJoinOptions(true)).toEqual({ mode: "listen", sharePastMessages: false });

    const rows = buildRows([e1, ge, e2]);
    expect(rows.map((r) => r.kind)).toEqual(["events", "groupEvent", "events"]);
  });

  it("renders centered GroupEventPill without noticed prefix and groups MentionList into In this group / Add to group", () => {
    const pill = renderToStaticMarkup(
      <GroupEventPill block={{ kind: "mode_changed", text: "Sam switched to @only", agentId: "sam", mode: "mention" }} />,
    );
    expect(pill).toContain('data-testid="group-event-pill"');
    expect(pill).toContain("Sam switched to @only");
    expect(pill).not.toContain("noticed");

    const mentions = renderToStaticMarkup(
      <MentionList
        items={[
          {
            id: "maya",
            name: "Maya",
            kind: "agent",
            here: true,
            handle: "Maya",
            mode: "listen",
            isLead: true,
            role: "Chief of Staff",
          },
          {
            id: "eli",
            name: "Eli",
            kind: "agent",
            here: false,
            handle: "Eli",
            mode: "listen",
            isGuest: true,
            homeSpaceName: "Personal",
            role: "Research",
            defaultSharePastMessages: false,
          },
        ]}
        onPick={vi.fn()}
      />,
    );
    expect(mentions).toContain("IN THIS GROUP");
    expect(mentions).toContain("ADD TO GROUP");
    expect(mentions).toContain("Lead");
    expect(mentions).toContain("Smart");
    expect(mentions).toContain("Guest");
    expect(mentions).toContain("+ Add");
  });
});
