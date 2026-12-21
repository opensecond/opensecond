import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { appId, appMark, appName } from "./knownApps";

vi.mock("react-native-svg", () => ({
  default: "svg",
  ...Object.fromEntries(["Defs", "G", "LinearGradient", "Mask", "Path", "RadialGradient", "Rect", "Stop"].map((n) => [n, n])),
}));
const { BRAND_MARKS } = await import("./logos/brandMarks");

const desktop = (path: string) => fileURLToPath(new URL(`../../../../desktop/src/${path}`, import.meta.url));

describe("an app's name", () => {
  it("is written as Desktop writes it", () => {
    const written: Record<string, string> = {
      acp: "Antigravity",
      imessage: "iMessage",
      openai: "OpenAI",
      openrouter: "OpenRouter",
      homeassistant: "Home Assistant",
      hands: "Mac Hands",
      pool: "Model Pool",
      mcp: "MCP",
      codex: "ChatGPT",
      whatsapp: "WhatsApp",
      gcal: "Google Calendar",
      google_drive: "Google Drive",
      Slack: "Slack",
    };
    for (const [connector, name] of Object.entries(written)) expect(appName(connector), connector).toBe(name);
  });

  it("capitalizes the words of one it doesn't know, even an odd one", () => {
    expect(appName("river-gauge")).toBe("River Gauge");
    expect(appName("constructor")).toBe("Constructor");
    expect(appName("")).toBe("Other");
  });

  it("is one app however its connector is written", () => {
    expect(["gcal", "google-calendar", "Google Calendar", "googlecalendar"].map(appId)).toEqual(Array(4).fill("google-calendar"));
  });
});

describe("an app's mark", () => {
  it("is its own logo, whatever the connector is called", () => {
    const logos: Record<string, string> = {
      acp: "antigravity",
      claude: "claude",
      chrome: "chrome",
      slack: "slack",
      whatsapp: "whatsapp",
      gmail: "gmail",
      github: "github",
      gdrive: "googledrive",
      "google-calendar": "googlecalendar",
      codex: "openai",
    };
    for (const [connector, brand] of Object.entries(logos)) expect(appMark(connector).logo, connector).toBe(brand);
  });

  it("is an icon for what has no logo, by its kind when unknown", () => {
    expect(appMark("hands").icon).toBe("laptop-outline");
    expect(appMark("pool", "ai").icon).toBe("layers-outline");
    expect(appMark("mcp", "mcp").icon).toBe("git-network-outline");
    expect(appMark("northwind", "ai").icon).toBe("sparkles-outline");
    expect(appMark("northwind").icon).toBe("grid-outline");
  });
});

describe("the brand logos", () => {
  const files = [
    ...readdirSync(desktop("design-system/logos")).map((f) => `design-system/logos/${f}`),
    "features/connections/logos/imessage.svg",
  ].filter((f) => f.endsWith(".svg"));

  it("are Desktop's, every one, in ink exactly where Desktop's are one colour", () => {
    const brands = Object.fromEntries(
      files.map((f) => [f.replace(/^.*\/|\.svg$/g, ""), readFileSync(desktop(f), "utf8").includes("currentColor")]),
    );
    expect(Object.fromEntries(Object.entries(BRAND_MARKS).map(([id, m]) => [id, m.mono]))).toEqual(brands);
  });

  it("draw one-colour marks in the ink given, and the rest in their own colours", () => {
    for (const [id, mark] of Object.entries(BRAND_MARKS))
      expect(JSON.stringify(mark.draw("#123456")).includes("#123456"), id).toBe(mark.mono);
  });
});
