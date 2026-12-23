import type { StoreApi } from "zustand";
import { createStore } from "zustand/vanilla";
import { ApiError, type OpenSecondApi, type ThemeChange, type ThemeChoice, type ThemePage, type ThemeReply } from "@/api";
import { inBackground } from "@/log";
import { builtInTheme, isCurrentThemePage, normalizeThemePage, resolveThemeOptions } from "@/theme/builtIn";
import { applyHighContrastTokens } from "@/theme/colors";
import { appearanceForLight, WARM_PRESET } from "@/theme/warm";
import type { PrefsState } from "./prefs";

export interface ThemeState {
  /** A change on its way to OpenSecond. */
  saving: boolean;
  /** Why the last change didn't take. */
  error: string | null;
  /** Fetches the theme (and sends what was changed offline, and the old local appearance once). */
  refresh: () => Promise<void>;
  /** The choice a state poll carried: fetches the theme when another device changed it, sends a held change. */
  noteState: (choice: ThemeChoice | null | undefined) => void;
  /**
   * Applies a change at once and saves it. Any preset, appearance, tint, density, radius, font, contrast or chat style
   * works offline (from the cached presets, sent later); a custom accent needs the server, and its preview's answer to
   * show before the server's.
   */
  choose: (change: ThemeChange, preview?: ThemePage) => Promise<void>;
  /** A custom accent's tokens and contrast, nothing saved. */
  preview: (accent: string, signal?: AbortSignal) => Promise<ThemePage>;
}

/** The theme on screen: OpenSecond's current v2 answer, or the built-in Linear v2 theme in this phone's old appearance. */
export function currentTheme(prefs: Pick<PrefsState, "themeCache" | "theme">): ThemePage {
  if (prefs.themeCache && isCurrentThemePage(prefs.themeCache)) return normalizeThemePage(prefs.themeCache);
  return { ...builtInTheme, choice: { ...builtInTheme.choice, appearance: prefs.theme } };
}

/**
 * What the ThemeProvider draws: the page as OpenSecond keeps it, or, in the warm look (this phone's default), the same
 * page's density, corners, type and contrast in Morning or Evening, whichever the light switch says (the phone's own
 * light unless you picked one). The server's choice is left as it is, so the classic look comes back unchanged.
 */
export function shownTheme(
  page: ThemePage,
  prefs: Pick<PrefsState, "look" | "light">,
): { appearance: ThemePage["choice"]["appearance"]; choice: ThemePage["choice"] } {
  if (prefs.look !== "warm") return { appearance: page.choice.appearance, choice: page.choice };
  const appearance = appearanceForLight(prefs.light);
  return { appearance, choice: { ...page.choice, preset: WARM_PRESET, appearance } };
}

/** What a change looks like before the server answers; null when it can't be known here (a custom accent, unpreviewed). */
export function applyLocally(page: ThemePage, change: ThemeChange, preview?: ThemePage): ThemePage | null {
  const prevOptions = resolveThemeOptions(page.choice);
  const nextOptions = resolveThemeOptions({
    density: change.density ?? prevOptions.density,
    radius: change.radius ?? prevOptions.radius,
    font: change.font ?? prevOptions.font,
    contrast: change.contrast ?? prevOptions.contrast,
    chatStyle: change.chatStyle ?? prevOptions.chatStyle,
  });
  const nextPresetId = change.preset ?? page.choice.preset;
  const preset = page.presets.find((p) => p.id === nextPresetId);
  let next: ThemePage = {
    ...page,
    choice: {
      ...page.choice,
      ...nextOptions,
      ...(change.appearance ? { appearance: change.appearance } : {}),
      ...(change.emberTint ? { emberTint: change.emberTint } : {}),
    },
  };

  if (typeof change.accent === "string") {
    if (!preview) return null;
    next = {
      ...next,
      tokens: preview.tokens,
      contrast: preview.contrast,
      choice: { ...next.choice, accent: preview.choice.accent },
    };
    if (nextOptions.contrast === "high" && resolveThemeOptions(preview.choice).contrast !== "high") {
      next = {
        ...next,
        tokens: {
          light: applyHighContrastTokens(next.tokens.light),
          dark: applyHighContrastTokens(next.tokens.dark),
        },
      };
    }
  } else if (change.preset != null && change.accent === undefined && page.choice.accent !== null) {
    // A preset under a custom accent: the accent stays, while contrast updates border/muted/faint if needed.
    next = { ...next, choice: { ...next.choice, preset: change.preset } };
    if (nextOptions.contrast !== prevOptions.contrast) {
      if (!preset) return null;
      const baseLight = { ...next.tokens.light, border: preset.light.border, muted: preset.light.muted, faint: preset.light.faint };
      const baseDark = { ...next.tokens.dark, border: preset.dark.border, muted: preset.dark.muted, faint: preset.dark.faint };
      next = {
        ...next,
        tokens:
          nextOptions.contrast === "high"
            ? { light: applyHighContrastTokens(baseLight), dark: applyHighContrastTokens(baseDark) }
            : { light: baseLight, dark: baseDark },
      };
    }
  } else if (change.preset !== undefined || change.accent === null) {
    if (!preset) return null;
    next = {
      ...next,
      tokens:
        nextOptions.contrast === "high"
          ? { light: applyHighContrastTokens(preset.light), dark: applyHighContrastTokens(preset.dark) }
          : { light: preset.light, dark: preset.dark },
      choice: { ...next.choice, preset: nextPresetId, accent: null },
    };
  } else if (nextOptions.contrast !== prevOptions.contrast) {
    if (next.choice.accent === null) {
      if (!preset) return null;
      next = {
        ...next,
        tokens:
          nextOptions.contrast === "high"
            ? { light: applyHighContrastTokens(preset.light), dark: applyHighContrastTokens(preset.dark) }
            : { light: preset.light, dark: preset.dark },
      };
    } else if (nextOptions.contrast === "high") {
      const baseLight = preset
        ? { ...next.tokens.light, border: preset.light.border, muted: preset.light.muted, faint: preset.light.faint }
        : next.tokens.light;
      const baseDark = preset
        ? { ...next.tokens.dark, border: preset.dark.border, muted: preset.dark.muted, faint: preset.dark.faint }
        : next.tokens.dark;
      next = {
        ...next,
        tokens: { light: applyHighContrastTokens(baseLight), dark: applyHighContrastTokens(baseDark) },
      };
    } else {
      if (!preset) return null;
      next = {
        ...next,
        tokens: {
          light: { ...next.tokens.light, border: preset.light.border, muted: preset.light.muted, faint: preset.light.faint },
          dark: { ...next.tokens.dark, border: preset.dark.border, muted: preset.dark.muted, faint: preset.dark.faint },
        },
      };
    }
  }

  return next;
}

/** The page in a POST's answer, without its `ok`. */
function pageOf({ ok: _ok, error: _error, ...page }: ThemeReply): ThemePage {
  return page;
}

const reason = (cause: unknown) => (cause instanceof Error ? cause.message : "no reason given");
const unreachable = (cause: unknown) => cause instanceof ApiError && cause.unreachable;

/**
 * OpenSecond's theme, kept in the prefs (so it's there offline and at the next launch) and applied live. The state poll says
 * when it changed elsewhere (`theme.at`); a change made here shows at once and goes back if the server refuses it.
 */
export function createThemeStore(api: OpenSecondApi, prefs: StoreApi<PrefsState>) {
  let inflight: Promise<void> | null = null;
  // Bumped by every change made here: a fetch that started before one answers with the old choice, and is dropped.
  let changes = 0;
  // Tracks the last seen `choice.at` from an older v1 server so we do not re-poll on every 3s state tick.
  let v1ServerAt: string | null | undefined = undefined;

  function acceptPage(page: ThemePage) {
    if (isCurrentThemePage(page)) {
      v1ServerAt = undefined;
      prefs.getState().setThemeCache(normalizeThemePage(page));
    } else {
      v1ServerAt = page.choice.at;
    }
  }

  return createStore<ThemeState>()((set, get) => {
    async function sync(): Promise<void> {
      const started = changes;
      const p = prefs.getState();
      let held = p.themePending;
      if (!p.themeMigrated) {
        // The first answer decides the old local appearance: kept only if no device ever chose.
        const page = await api.theme.get();
        if (page.choice.at === null && p.theme !== "system") held = { appearance: p.theme, ...held };
        prefs.getState().setThemeMigrated();
        if (!held) {
          if (started === changes) acceptPage(page);
          return;
        }
      }
      if (held) {
        try {
          const page = pageOf(await api.theme.set(held));
          if (prefs.getState().themePending === p.themePending) prefs.getState().setThemePending(null);
          if (started === changes) acceptPage(page);
          return;
        } catch (cause) {
          if (unreachable(cause)) throw cause;
          // Refused (a preset or option unknown to the server): drop it and take the server's.
          prefs.getState().setThemePending(null);
        }
      }
      const page = await api.theme.get();
      if (started === changes) acceptPage(page);
    }

    return {
      saving: false,
      error: null,
      refresh() {
        inflight ??= sync()
          .catch(() => undefined) // offline or an older server: the cache stays
          .finally(() => (inflight = null));
        return inflight;
      },
      noteState(choice) {
        if (!choice) return;
        const p = prefs.getState();
        if (v1ServerAt !== undefined && v1ServerAt === choice.at && !p.themePending) return;
        if (
          p.themePending ||
          !p.themeMigrated ||
          !p.themeCache ||
          !isCurrentThemePage(p.themeCache) ||
          p.themeCache.choice.at !== choice.at
        ) {
          inBackground(get().refresh(), "theme: refresh");
        }
      },
      async choose(change, preview) {
        changes++;
        const before = prefs.getState();
        const local = applyLocally(currentTheme(before), change, preview);
        if (local) prefs.getState().setThemeCache(local);
        set({ saving: true, error: null });
        const held = { ...before.themePending, ...change };
        try {
          const page = pageOf(await api.theme.set(held));
          prefs.getState().setThemePending(null);
          acceptPage(page);
          prefs.getState().setThemeMigrated(); // your choice now: the old local appearance has nothing to add
          set({ saving: false });
        } catch (cause) {
          if (unreachable(cause) && local && typeof change.accent !== "string") {
            // Kept here and sent when OpenSecond answers again.
            prefs.getState().setThemePending(held);
            set({ saving: false });
            return;
          }
          if (local && prefs.getState().themeCache === local) prefs.getState().setThemeCache(before.themeCache);
          set({
            saving: false,
            error: unreachable(cause) ? "A custom colour needs OpenSecond's server: it can't be reached" : reason(cause),
          });
          if (!unreachable(cause)) inBackground(get().refresh(), "theme: refresh");
        }
      },
      async preview(accent, signal) {
        return pageOf(await api.theme.preview(accent, signal));
      },
    };
  });
}
