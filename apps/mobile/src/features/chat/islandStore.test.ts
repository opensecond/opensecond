import { afterEach, describe, expect, it } from "vitest";
import { islandStore, islandVisible } from "./islandStore";

afterEach(() => islandStore.reset());

describe("hiding a room's island", () => {
  it("shows unless hidden, and comes back only when something new goes live", () => {
    expect(islandVisible(["r:1"], null)).toBe(true);
    const hidden = new Set(["r:1", "w:2"]);
    expect(islandVisible(["r:1", "w:2"], hidden)).toBe(false);
    expect(islandVisible(["r:1"], hidden)).toBe(false);
    expect(islandVisible([], hidden)).toBe(false);
    // A new run, or a thread that turns to wait on you, brings it back.
    expect(islandVisible(["r:1", "r:3"], hidden)).toBe(true);
    expect(islandVisible(["w:1"], hidden)).toBe(true);
  });

  it("remembers per room what was live, and shows again on request", () => {
    islandStore.hide(5, ["r:1"]);
    expect(islandStore.get(5).keys).toEqual(new Set(["r:1"]));
    expect(islandStore.get(6).keys).toBeNull();
    islandStore.show(5);
    expect(islandStore.get(5).keys).toBeNull();
  });
});
