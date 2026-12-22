import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { AgentBrainView, PickerInstance } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, accessibilityState }: Props) {
    const selected = (accessibilityState as { selected?: boolean; checked?: boolean } | undefined) ?? {};
    return (
      <Tag tag={tag} testID={testID} label={accessibilityLabel} selected={selected.selected} checked={selected.checked}>
        {children}
      </Tag>
    );
  }
  return Box;
}

function Tag({
  tag,
  children,
  testID,
  label,
  selected,
  checked,
}: {
  tag: "div" | "span";
  children?: ReactNode;
  testID?: string;
  label?: string;
  selected?: boolean;
  checked?: boolean;
}) {
  const El = tag;
  return (
    <El data-testid={testID} aria-label={label} aria-selected={selected} aria-checked={checked}>
      {children}
    </El>
  );
}

vi.mock("expo-haptics", () => ({ selectionAsync: async () => undefined }));
vi.mock("@/state/queries", () => ({
  useAgentBrain: () => ({ data: null, isPending: false, isError: false }),
  usePicker: () => ({ data: { instances: [] } }),
  useUpdateAgentBrain: () => ({ mutate: vi.fn(), isPending: false, error: null }),
}));
vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  ScrollView: box("div"),
  Pressable: box("div"),
  Text: box("span"),
  Switch: ({ value, testID, accessibilityLabel }: { value: boolean; testID?: string; accessibilityLabel?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={accessibilityLabel} checked={value} readOnly />
  ),
}));
vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: Props) => <svg data-testid={testID}>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
  Rect: () => <rect />,
  Stop: () => <stop />,
  ...Object.fromEntries(
    ["Defs", "G", "LinearGradient", "Mask", "RadialGradient"].map((n) => [n, ({ children }: Props) => <g>{children}</g>]),
  ),
}));

const colors = {
  background: "#0D0D0D",
  surface: "#141414",
  surfaceL2: "#191919",
  surfaceL3: "#212121",
  controlFill: "#191919",
  controlEdge: "#353535",
  borderDefault: "#2A2A2A",
  text: "#F5F2EC",
  textSecondary: "#B0ACA6",
  textTertiary: "#94908A",
  brand: "#F5F2EC",
  onBrand: "#0D0D0D",
};
const warm = {
  sun: "#FFB84D",
  sunInk: "#1B1712",
  okDot: "#3BA56E",
  work: "#4A9FE8",
  paper: "#0D0D0D",
  glassEdge: "rgba(255,255,255,0.10)",
  cast: { lead: "#F2B44E", coder: "#4A9FE8", scout: "#8F78EE", everyday: "#F0705F", guard: "#4CC38A" },
};

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors,
    warm,
    type: { body: {}, footnote: {}, caption: {}, headline: {} },
  }),
}));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Sheet: ({ children, title }: Props & { title?: string }) => (
    <section>
      <h1>{title}</h1>
      {children}
    </section>
  ),
  TeammateAvatar: ({ name }: { name: string }) => <b aria-label={name} />,
  Text: box("span"),
}));

const { AgentAdvancedAiDisclosure, AgentModelsSectionView } = await import("./AgentModelsSection");
const { AgentConfigSheetContent } = await import("./AgentConfigSheet");
const { RoleModelPickerContent } = await import("./RoleModelPickerSheet");

const THINKING_SPEC = {
  kind: "select" as const,
  id: "effort",
  label: "Thinking level",
  role: "reasoning" as const,
  default: "medium",
  choices: [
    { value: "low", label: "Low" },
    { value: "medium", label: "Medium" },
    { value: "high", label: "High" },
    { value: "xhigh", label: "Extra" },
  ],
};

const INSTANCES: PickerInstance[] = [
  {
    id: "acp",
    driver: "acp",
    device: "linux-studio",
    label: "Antigravity",
    initials: "AG",
    auth: "subscription",
    available: true,
    models: [
      { id: "gemini-helium", name: "Gemini Helium", shortName: "Helium", isDefault: true, options: [THINKING_SPEC] },
      { id: "gemini-neon", name: "Gemini Neon", shortName: "Neon", isDefault: false, options: [THINKING_SPEC] },
      { id: "gemini-carbon", name: "Gemini Carbon", shortName: "Carbon", isDefault: false, options: [THINKING_SPEC] },
      { id: "gemini-hydrogen", name: "Gemini Hydrogen", shortName: "Hydrogen", isDefault: false, options: [THINKING_SPEC] },
      { id: "gemini-pro-orchestrator-neon", name: "Orchestrator (Neon)", shortName: "Orchestrator (Neon)", isDefault: false, options: [] },
    ],
    modes: [],
  },
  {
    id: "acp",
    driver: "acp",
    device: "mac",
    label: "Antigravity",
    initials: "AG",
    auth: "subscription",
    available: true,
    models: [{ id: "gemini-helium", name: "Gemini Helium", shortName: "Helium", isDefault: true, options: [THINKING_SPEC] }],
    modes: [],
  },
];

const BRAIN: AgentBrainView = {
  agentId: "main",
  primary: {
    device: "linux-studio",
    instanceId: "acp",
    driver: "acp",
    continuationFamily: "acp:acp",
    model: "gemini-helium",
  },
  options: { effort: "medium" },
  work: {
    device: "linux-studio",
    instanceId: "acp",
    driver: "acp",
    continuationFamily: "acp:acp",
    model: "gemini-neon",
  },
  workOptions: { effort: "high" },
  lowEffortEvents: true,
  strictProvider: true,
};

describe("Mobile Agent Models UI", () => {
  it("renders MODELS section with real Antigravity SVG logos, roles, and toggles", () => {
    const html = renderToStaticMarkup(
      <AgentConfigSheetContent
        agentId="main"
        agentName="Atlas"
        brain={BRAIN}
        instances={INSTANCES}
        onOpenRole={vi.fn()}
        onToggleLowEffort={vi.fn()}
        onToggleStrictProvider={vi.fn()}
        onOpenDetails={vi.fn()}
      />,
    );
    expect(html).toContain("MODELS");
    expect(html).toContain("Chat &amp; Orchestration");
    expect(html).toContain("Answers you, triages events &amp; dispatches tasks");
    expect(html).toContain("Gemini Helium · Medium");
    expect(html).toContain("Fast background checks");
    expect(html).toContain("Use Low thinking on quiet watch &amp; event checks");
    expect(html).toContain("Threads &amp; Deep Work");
    expect(html).toContain("Coding sessions &amp; background task runs");
    expect(html).toContain("Gemini Neon · High");
    expect(html).toContain("Stay on selected provider");
    expect(html).toContain("Never fall back to another AI provider");
    expect(html).toContain('data-testid="brand-antigravity"');
  });

  it("renders older-server fallback when brain is null", () => {
    const html = renderToStaticMarkup(
      <AgentModelsSectionView
        brain={null}
        instances={[]}
        onOpenRole={vi.fn()}
        onToggleLowEffort={vi.fn()}
        onToggleStrictProvider={vi.fn()}
      />,
    );
    expect(html).toContain("Model roles unavailable");
  });

  it("renders role picker sub-sheet with engine group, Antigravity mark, and inline Thinking pills", () => {
    const html = renderToStaticMarkup(
      <RoleModelPickerContent
        role="primary"
        instances={INSTANCES}
        selectedModelId="gemini-helium"
        selectedDriver="acp"
        selectedThinkingLevel="medium"
        onPick={vi.fn()}
      />,
    );
    expect(html).toContain("Antigravity");
    expect(html).toContain("Linux Studio &amp; Mac");
    expect(html).toContain('data-testid="brand-antigravity"');
    expect(html).toContain('data-testid="thinking-pill-bar"');
    expect(html).toContain('data-testid="thinking-pill-low"');
    expect(html).toContain('data-testid="thinking-pill-medium" aria-label="Medium thinking" aria-checked="true"');
    expect(html).toContain('data-testid="thinking-pill-high"');
    expect(html).toContain('data-testid="thinking-pill-xhigh"');
    expect(html).toContain("Gemini Carbon");
    expect(html).toContain("Gemini Hydrogen");
    expect(html).toContain("Orchestrator (Neon)");
  });

  it("uses friendly teammate copy in AgentConfigSheetContent", () => {
    const html = renderToStaticMarkup(
      <AgentConfigSheetContent
        agentId="helper"
        agentName="Helper"
        brain={BRAIN}
        instances={INSTANCES}
        onOpenRole={vi.fn()}
        onToggleLowEffort={vi.fn()}
        onToggleStrictProvider={vi.fn()}
        onOpenDetails={vi.fn()}
      />,
    );
    expect(html).toContain("Teammate");
    expect(html).toContain("Profile, limits &amp; approvals");
    expect(html).not.toContain("Configured agent");
    expect(html).not.toContain("Persona &amp; instructions");
  });

  it("collapses AI & Speed (Advanced) by default with summary pill and reveals model controls when expanded", () => {
    const collapsed = renderToStaticMarkup(
      <AgentAdvancedAiDisclosure
        brain={null}
        instances={[]}
        onOpenRole={vi.fn()}
        onToggleLowEffort={vi.fn()}
        onToggleStrictProvider={vi.fn()}
        advancedExtras={<div>Agent ID: helper</div>}
      />,
    );
    expect(collapsed).toContain("AI &amp; Speed (Advanced)");
    expect(collapsed).toContain("Automatic");
    expect(collapsed).not.toContain("Chat &amp; Orchestration");
    expect(collapsed).not.toContain("Agent ID: helper");

    const expanded = renderToStaticMarkup(
      <AgentAdvancedAiDisclosure
        brain={BRAIN}
        instances={INSTANCES}
        expanded
        onOpenRole={vi.fn()}
        onToggleLowEffort={vi.fn()}
        onToggleStrictProvider={vi.fn()}
        advancedExtras={<div>Agent ID: helper</div>}
      />,
    );
    expect(expanded).toContain("Gemini Helium");
    expect(expanded).toContain('data-testid="agent-advanced-ai-body"');
    expect(expanded).toContain("Chat &amp; Orchestration");
    expect(expanded).toContain("Fast background checks");
    expect(expanded).toContain("Threads &amp; Deep Work");
    expect(expanded).toContain("Stay on selected provider");
    expect(expanded).toContain("Agent ID: helper");
  });
});
