import { describe, expect, it } from "vitest";
import { serverLabel, welcomeLine } from "./welcome";

describe("the welcome's line", () => {
  it("greets the part of the day and counts the cast", () => {
    expect(welcomeLine(8)).toBe("Good morning. Five teammates are ready when you are.");
    expect(welcomeLine(14)).toBe("Good afternoon. Five teammates are ready when you are.");
    expect(welcomeLine(21)).toBe("Good evening. Five teammates are ready when you are.");
    expect(welcomeLine(2)).toBe("Good evening. Five teammates are ready when you are.");
  });
});

describe("the name a refusal is told under", () => {
  it("is the pinned computer, else the server's host, else your server", () => {
    expect(serverLabel("Studio Mac", "https://studio.local:18990")).toBe("Studio Mac");
    expect(serverLabel(null, "https://studio.local:18990/api")).toBe("studio.local:18990");
    expect(serverLabel(undefined, "northstar.example.com")).toBe("northstar.example.com");
    expect(serverLabel(null, "  ")).toBe("Your server");
    expect(serverLabel(null, null)).toBe("Your server");
  });
});
