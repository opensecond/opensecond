import { describe, expect, it } from "vitest";
import type { StateStorage } from "zustand/middleware";
import type { ThemeChange, ThemeChoice, ThemePage } from "@/api";
import { createPrefsStore } from "@/state/prefs";
import { applyLocally, createThemeStore, currentTheme, shownTheme } from "@/state/theme";
import { fakeApi, json } from "@/test/fakes";
import { builtInTheme, resolveThemeOptions } from "@/theme/builtIn";
import { applyHighContrastTokens } from "@/theme/colors";

const linear = builtInTheme.presets.find((p) => p.id === "linear")!;
const purple = builtInTheme.presets.find((p) => p.id === "purple")!;

const settle = () => new Promise((done) => setTimeout(done, 10));

function memory(saved = new Map<string, string>()): StateStorage & { saved: Map<string, string> } {
  return { saved, getItem: (k) => saved.get(k) ?? null, setItem: (k, v) => void saved.set(k, v), removeItem: (k) => void saved.delete(k) };
}

/** A stand-in for OpenSecond's theme routes: one choice, resolved from the presets; `down` makes it unreachable. */
function setup(choice: Partial<ThemeChoice> = {}, version = 2) {
  const { server, api } = fakeApi();
  const net = { down: false, refuse: null as string | null, at: 0 };
  let saved: ThemeChoice = { ...builtInTheme.choice, preset: "linear", ...choice };
  const page = (c: ThemeChoice): ThemePage => {
    const preset = c.preset === "purple" ? purple : linear;
    const opts = resolveThemeOptions(c);
    const rawLight = { ...preset.light };
    const rawDark = { ...preset.dark };
    if (c.accent) rawLight.accent = rawDark.accent = c.accent;
    const tokens =
      opts.contrast === "high"
        ? { light: applyHighContrastTokens(rawLight), dark: applyHighContrastTokens(rawDark) }
        : { light: rawLight, dark: rawDark };
    return { ...builtInTheme, version, choice: c, tokens, presets: [linear, purple] };
  };
  server.on("GET", "/api/theme", () => {
    if (net.down) throw new TypeError("Network request failed");
    return json(200, page(saved));
  });
  server.on("POST", "/api/theme", ({ body }) => {
    if (net.down) throw new TypeError("Network request failed");
    if (net.refuse) return json(400, { ok: false, error: net.refuse });
    const { preview, ...change } = body as ThemeChange & { preview?: boolean };
    const next: ThemeChoice = {
      ...saved,
      preset: change.preset ?? saved.preset,
      appearance: change.appearance ?? saved.appearance,
      accent: change.accent === undefined ? saved.accent : change.accent,
      emberTint: change.emberTint ?? saved.emberTint,
      density: change.density ?? saved.density,
      radius: change.radius ?? saved.radius,
      font: change.font ?? saved.font,
      contrast: change.contrast ?? saved.contrast,
      chatStyle: change.chatStyle ?? saved.chatStyle,
      at: preview ? saved.at : `2026-11-25T10:00:0${++net.at}Z`,
    };
    if (!preview) saved = next;
    return json(200, { ok: true, ...page(next) });
  });
  const prefs = createPrefsStore(memory());
  const store = createThemeStore(api, prefs);
  return {
    server,
    net,
    prefs,
    store,
    posts: () =>
      server
        .to("/api/theme")
        .filter((r) => r.method === "POST")
        .map((r) => r.body),
  };
}

describe("theme sync", () => {
  it("shows the built-in Monochrome v3 theme in the phone's old appearance before OpenSecond ever answers", () => {
    const { prefs } = setup();
    prefs.getState().setTheme("dark");
    expect(currentTheme(prefs.getState())).toMatchObject({
      version: 3,
      choice: {
        preset: "monochrome",
        appearance: "dark",
        density: "comfortable",
        radius: "balanced",
        font: "sans",
        contrast: "standard",
        chatStyle: "open",
      },
      tokens: builtInTheme.tokens,
    });
  });

  it("invalidates stale v1 theme caches on migration and in currentTheme", async () => {
    const v1Cache: ThemePage = {
      ...builtInTheme,
      version: 1,
      choice: { preset: "paper", appearance: "dark", accent: null, emberTint: "ember", at: "2026-11-20T08:00:00Z" },
    };
    const storage = memory(
      new Map([["opensecond.prefs", JSON.stringify({ state: { theme: "dark", themeCache: v1Cache, room: 7 }, version: 1 })]]),
    );
    const prefs = createPrefsStore(storage);
    await prefs.persist.rehydrate();
    expect(prefs.getState().themeCache).toBeNull();
    expect(prefs.getState().room).toBe(7);
    expect(currentTheme(prefs.getState()).choice).toMatchObject({ preset: "monochrome", appearance: "dark" });

    // Even if a v1 page reaches memory directly, currentTheme rejects it in favor of the built-in Monochrome.
    prefs.getState().setThemeCache(v1Cache);
    expect(currentTheme(prefs.getState())).toMatchObject({ version: 3, choice: { preset: "monochrome" } });
  });

  it("ignores v1 server theme caches without spinning on state polls", async () => {
    const { store, prefs, server } = setup({ preset: "paper", at: "2026-11-20T08:00:00Z" }, 1);
    await store.getState().refresh();
    expect(prefs.getState().themeCache).toBeNull();
    expect(currentTheme(prefs.getState())).toMatchObject({ version: 3, choice: { preset: "monochrome" } });

    const gets = () => server.to("/api/theme").filter((r) => r.method === "GET").length;
    store.getState().noteState({ preset: "paper", appearance: "system", accent: null, at: "2026-11-20T08:00:00Z" });
    await settle();
    expect(gets()).toBe(1);
  });

  it("still reads a v2 server's page (v3 only adds presets)", async () => {
    const { store, prefs } = setup({}, 2);
    await store.getState().refresh();
    expect(prefs.getState().themeCache?.version).toBe(2);
    expect(prefs.getState().themeCache?.choice.preset).toBe("linear");
  });

  it("caches the first answer and sends nothing when this phone was on System", async () => {
    const { store, prefs, posts } = setup();
    await store.getState().refresh();
    expect(prefs.getState().themeCache?.presets.map((p) => p.id)).toEqual(["linear", "purple"]);
    expect(prefs.getState().themeMigrated).toBe(true);
    expect(posts()).toEqual([]);
  });

  it("sends the old local appearance once, only when no device ever chose", async () => {
    const fresh = setup();
    fresh.prefs.getState().setTheme("dark");
    await fresh.store.getState().refresh();
    expect(fresh.posts()).toEqual([{ appearance: "dark" }]);
    expect(fresh.prefs.getState().themeCache?.choice).toMatchObject({ appearance: "dark", at: "2026-11-25T10:00:01Z" });
    await fresh.store.getState().refresh();
    expect(fresh.posts()).toHaveLength(1);

    const chosen = setup({ appearance: "light", at: "2026-11-20T08:00:00Z" });
    chosen.prefs.getState().setTheme("dark");
    await chosen.store.getState().refresh();
    expect(chosen.posts()).toEqual([]);
    expect(chosen.prefs.getState().themeCache?.choice.appearance).toBe("light");
  });

  it("fetches again only when the state says another device changed it", async () => {
    const { store, server } = setup({ at: "2026-11-20T08:00:00Z" });
    await store.getState().refresh();
    const gets = () => server.to("/api/theme").filter((r) => r.method === "GET").length;
    store.getState().noteState({ ...builtInTheme.choice, at: "2026-11-20T08:00:00Z" });
    await settle();
    expect(gets()).toBe(1);
    store.getState().noteState({ ...builtInTheme.choice, preset: "purple", at: "2026-11-25T09:00:00Z" });
    await settle();
    expect(gets()).toBe(2);
    store.getState().noteState(undefined); // a server on older code
    expect(gets()).toBe(2);
  });

  it("applies a preset at once and keeps the server's answer", async () => {
    const { store, prefs, posts } = setup();
    await store.getState().refresh();
    const sent = store.getState().choose({ preset: "purple", accent: null });
    expect(prefs.getState().themeCache?.tokens.light.accent).toBe("#7C3AED");
    await sent;
    expect(posts()).toEqual([{ preset: "purple", accent: null }]);
    expect(prefs.getState().themeCache?.choice).toMatchObject({ preset: "purple", at: "2026-11-25T10:00:01Z" });
  });

  it("syncs density, radius, font, contrast, and chatStyle optimistically and across POST/GET round-trip", async () => {
    const { store, prefs, posts } = setup();
    await store.getState().refresh();

    const pending = store.getState().choose({
      density: "compact",
      radius: "sharp",
      font: "editorial",
      contrast: "high",
      chatStyle: "bubbles",
    });
    expect(prefs.getState().themeCache?.choice).toMatchObject({
      density: "compact",
      radius: "sharp",
      font: "editorial",
      contrast: "high",
      chatStyle: "bubbles",
    });
    expect(prefs.getState().themeCache?.tokens.light.border).toBe(applyHighContrastTokens(linear.light).border);
    await pending;

    expect(posts()).toEqual([
      {
        density: "compact",
        radius: "sharp",
        font: "editorial",
        contrast: "high",
        chatStyle: "bubbles",
      },
    ]);

    prefs.getState().setThemeCache(null);
    await store.getState().refresh();
    expect(prefs.getState().themeCache?.choice).toMatchObject({
      density: "compact",
      radius: "sharp",
      font: "editorial",
      contrast: "high",
      chatStyle: "bubbles",
    });
  });

  it("switches a preset offline from the cache and sends it when OpenSecond answers again", async () => {
    const { store, prefs, net, posts } = setup();
    await store.getState().refresh();
    net.down = true;
    await store.getState().choose({ preset: "purple", accent: null });
    await store.getState().choose({ appearance: "dark" });
    await store.getState().choose({ density: "spacious", chatStyle: "bubbles" });
    expect(currentTheme(prefs.getState())).toMatchObject({
      choice: { preset: "purple", appearance: "dark", density: "spacious", chatStyle: "bubbles" },
    });
    expect(prefs.getState().themeCache?.tokens.dark.accent).toBe("#A78BFA");
    expect(prefs.getState().themePending).toEqual({
      preset: "purple",
      accent: null,
      appearance: "dark",
      density: "spacious",
      chatStyle: "bubbles",
    });
    expect(store.getState().error).toBeNull();

    net.down = false;
    store.getState().noteState(builtInTheme.choice);
    await settle();
    expect(posts().at(-1)).toEqual({
      preset: "purple",
      accent: null,
      appearance: "dark",
      density: "spacious",
      chatStyle: "bubbles",
    });
    expect(prefs.getState().themePending).toBeNull();
    expect(prefs.getState().themeCache?.choice).toMatchObject({
      preset: "purple",
      appearance: "dark",
      density: "spacious",
      chatStyle: "bubbles",
    });
    expect(prefs.getState().themeCache?.choice.at).not.toBeNull();
  });

  it("tints the ember at once, offline too, keeping the preset, and sends the tint alone", async () => {
    const { store, prefs, net, posts } = setup({ preset: "purple" });
    await store.getState().refresh();
    const sent = store.getState().choose({ emberTint: "coral" });
    expect(prefs.getState().themeCache?.choice).toMatchObject({ preset: "purple", emberTint: "coral" });
    await sent;
    expect(posts()).toEqual([{ emberTint: "coral" }]);
    expect(prefs.getState().themeCache?.choice).toMatchObject({ preset: "purple", emberTint: "coral" });

    net.down = true;
    await store.getState().choose({ emberTint: "blue" });
    expect(currentTheme(prefs.getState()).choice.emberTint).toBe("blue");
    expect(prefs.getState().themePending).toEqual({ emberTint: "blue" });
  });

  it("keeps an offline change across a restart", async () => {
    const storage = memory();
    const { server, api } = fakeApi();
    server.on("POST", "/api/theme", () => {
      throw new TypeError("Network request failed");
    });
    const prefs = createPrefsStore(storage);
    prefs.getState().setThemeCache({ ...builtInTheme, presets: [linear, purple] });
    await createThemeStore(api, prefs).getState().choose({ preset: "purple", accent: null });
    const again = createPrefsStore(storage);
    await again.persist.rehydrate();
    expect(again.getState().themePending).toEqual({ preset: "purple", accent: null });
    expect(again.getState().themeCache?.choice.preset).toBe("purple");
  });

  it("goes back when the server refuses, and says why", async () => {
    const { store, prefs, net } = setup();
    await store.getState().refresh();
    net.refuse = "preset: one of linear, graphite";
    await store.getState().choose({ preset: "purple", accent: null });
    expect(prefs.getState().themeCache?.choice.preset).toBe("linear");
    expect(prefs.getState().themeCache?.tokens.light.accent).toBe("#4F46E5");
    expect(store.getState().error).toBe("preset: one of linear, graphite");
    expect(prefs.getState().themePending).toBeNull();
  });

  it("needs the server for a custom colour: previewed, applied, or refused offline", async () => {
    const { store, prefs, net, posts } = setup();
    await store.getState().refresh();
    const preview = await store.getState().preview("#BE123C");
    expect(preview.tokens.light.accent).toBe("#BE123C");
    expect(prefs.getState().themeCache?.choice.accent).toBeNull(); // nothing saved, nothing applied

    net.down = true;
    await store.getState().choose({ accent: "#BE123C" }, preview);
    expect(prefs.getState().themeCache?.choice.accent).toBeNull();
    expect(prefs.getState().themePending).toBeNull();
    expect(store.getState().error).toMatch(/needs OpenSecond's server/);

    net.down = false;
    await store.getState().choose({ accent: "#BE123C" }, preview);
    expect(posts().at(-1)).toEqual({ accent: "#BE123C" });
    expect(prefs.getState().themeCache?.choice.accent).toBe("#BE123C");
    expect(store.getState().error).toBeNull();
  });
});

describe("a change before the server answers", () => {
  const page = {
    ...builtInTheme,
    choice: { ...builtInTheme.choice, preset: "linear" },
    tokens: { light: linear.light, dark: linear.dark },
    presets: [linear, purple],
  };

  it("resolves a preset from the cached ones, and can't resolve one it doesn't have", () => {
    expect(applyLocally(page, { preset: "purple", accent: null })?.tokens.dark.accent).toBe("#A78BFA");
    expect(applyLocally(page, { preset: "teal", accent: null })).toBeNull();
  });

  it("toggles high contrast on and back to standard cleanly", () => {
    const high = applyLocally(page, { contrast: "high" });
    expect(high?.tokens.dark.faint).toBe("#ABB0BA");
    const standard = applyLocally(high!, { contrast: "standard" });
    expect(standard?.tokens).toEqual(page.tokens);
  });

  it("clears a custom accent back to its preset's", () => {
    const custom = {
      ...page,
      choice: { ...page.choice, accent: "#BE123C" },
      tokens: { light: { ...linear.light, accent: "#BE123C" }, dark: linear.dark },
    };
    expect(applyLocally(custom, { accent: null })).toMatchObject({
      choice: { preset: "linear", accent: null },
      tokens: { light: { accent: "#4F46E5" } },
    });
  });

  it("knows a custom accent only from its preview", () => {
    expect(applyLocally(page, { accent: "#BE123C" })).toBeNull();
  });
});

describe("the look this phone shows", () => {
  it("draws the server's page in the warm look by default, in the light the switch says", () => {
    const page = builtInTheme;
    expect(shownTheme(page, { look: "warm", light: "system" })).toMatchObject({ appearance: "system", choice: { preset: "warm" } });
    expect(shownTheme(page, { look: "warm", light: "evening" }).appearance).toBe("dark");
    expect(shownTheme(page, { look: "warm", light: "morning" }).choice.appearance).toBe("light");
    // The classic look is the server's page, untouched.
    expect(shownTheme(page, { look: "classic", light: "evening" })).toEqual({ appearance: page.choice.appearance, choice: page.choice });
  });
});

describe("the warm look's switches on this phone", () => {
  it("start warm, following the phone's light, on every Space, and are kept across launches", async () => {
    const saved = new Map<string, string>();
    const storage: StateStorage = {
      getItem: (key) => saved.get(key) ?? null,
      setItem: (key, value) => void saved.set(key, value),
      removeItem: (key) => void saved.delete(key),
    };
    const store = createPrefsStore(storage);
    expect(store.getState()).toMatchObject({ look: "warm", light: "system", space: null });
    store.getState().setLight("evening");
    store.getState().setLook("classic");
    store.getState().setSpace(3);
    await Promise.resolve();
    const again = createPrefsStore(storage);
    await again.persist.rehydrate();
    expect(again.getState()).toMatchObject({ look: "classic", light: "evening", space: 3 });
  });
});
