import { describe, expect, it } from "vitest";
import { SHORT, disclosure } from "./disclosure";

describe("the disclosure", () => {
  it("names the server, what goes to it and on to the AI model, and what never goes", () => {
    const text = disclosure("https://server.example.com").join(" ");
    expect(text).toContain("https://server.example.com");
    for (const word of [
      "your own OpenSecond server",
      "addresses",
      "screenshots",
      "tab group",
      "runs scripts",
      "AI model",
      "cookies",
      "password",
      "Nothing goes to OpenSecond or third-party servers — only to your own server and your chosen AI provider.",
    ]) {
      expect(text).toContain(word);
    }
    expect(SHORT).toMatch(/AI model/);
  });
});
