import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { builtInTheme } from "./builtIn.ts";
import { tokensToCssVars, type ColorScheme } from "./cssTokens.ts";
import { PALETTES } from "./palette.ts";
import type { Appearance, ChatStyle, ContrastMode, Density, Radius, ThemeChoice, ThemePage } from "./types.ts";

export interface ThemeContextValue {
  choice: ThemeChoice;
  scheme: ColorScheme;
  density: Density;
  radius: Radius;
  contrast: ContrastMode;
  chatStyle: ChatStyle;
  reducedMotion: boolean;
  setAppearance: (appearance: Appearance) => void;
  setDensity: (density: Density) => void;
  setRadius: (radius: Radius) => void;
  setContrast: (contrast: ContrastMode) => void;
  setChatStyle: (chatStyle: ChatStyle) => void;
  setReducedMotion: (reduced: boolean | null) => void;
  applyServerThemePage: (serverPage: ThemePage) => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

function normalizeChoice(choice: ThemeChoice): ThemeChoice {
  return {
    ...choice,
    density: choice.density === "compact" || choice.density === "spacious" ? choice.density : "comfortable",
    radius: choice.radius === "sharp" || choice.radius === "rounded" ? choice.radius : "balanced",
    contrast: choice.contrast === "high" ? "high" : "standard",
    chatStyle: choice.chatStyle === "bubbles" ? "bubbles" : "open",
  };
}

function readMediaMatches(query: string): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(query).matches;
}

export interface ThemeProviderProps {
  initialPage?: ThemePage;
  initialAppearance?: Appearance;
  initialReducedMotion?: boolean | null;
  onSyncChrome?: (scheme: ColorScheme, backgroundHex: string) => void;
  children: ReactNode;
}

/**
 * One palette, light or dark, from the design canvas. The server's saved choice supplies only the appearance and the
 * layout options; any preset, accent or tint it still carries is ignored.
 */
export function ThemeProvider({
  initialPage = builtInTheme,
  initialAppearance,
  initialReducedMotion = null,
  onSyncChrome,
  children,
}: ThemeProviderProps) {
  const [choice, setChoice] = useState<ThemeChoice>(() =>
    normalizeChoice({ ...initialPage.choice, appearance: initialAppearance ?? initialPage.choice.appearance }),
  );
  const [systemDark, setSystemDark] = useState<boolean>(() => readMediaMatches("(prefers-color-scheme: dark)"));
  const [systemReducedMotion, setSystemReducedMotion] = useState<boolean>(() => readMediaMatches("(prefers-reduced-motion: reduce)"));
  const [reducedMotionOverride, setReducedMotionOverride] = useState<boolean | null>(initialReducedMotion);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return undefined;
    const darkMq = window.matchMedia("(prefers-color-scheme: dark)");
    const motionMq = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onDark = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    const onMotion = (e: MediaQueryListEvent) => setSystemReducedMotion(e.matches);
    darkMq.addEventListener("change", onDark);
    motionMq.addEventListener("change", onMotion);
    return () => {
      darkMq.removeEventListener("change", onDark);
      motionMq.removeEventListener("change", onMotion);
    };
  }, []);

  const scheme: ColorScheme =
    choice.appearance === "dark" ? "dark" : choice.appearance === "light" ? "light" : systemDark ? "dark" : "light";
  const density = choice.density ?? "comfortable";
  const radius = choice.radius ?? "balanced";
  const contrast = choice.contrast ?? "standard";
  const chatStyle = choice.chatStyle ?? "open";
  const reducedMotion = reducedMotionOverride ?? systemReducedMotion;

  useEffect(() => {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    for (const [key, value] of Object.entries(tokensToCssVars(scheme, { density, radius, contrast, chatStyle }))) {
      root.style.setProperty(key, value);
    }
    root.setAttribute("data-scheme", scheme);
    root.setAttribute("data-density", density);
    root.setAttribute("data-radius", radius);
    root.setAttribute("data-contrast", contrast);
    root.setAttribute("data-chat-style", chatStyle);
    root.setAttribute("data-reduced-motion", reducedMotion ? "true" : "false");
    onSyncChrome?.(scheme, PALETTES[scheme].bgPrimary);
  }, [scheme, density, radius, contrast, chatStyle, reducedMotion, onSyncChrome]);

  const update = useCallback((patch: Partial<ThemeChoice>) => setChoice((prev) => normalizeChoice({ ...prev, ...patch })), []);
  const setAppearance = useCallback((appearance: Appearance) => update({ appearance }), [update]);
  const setDensity = useCallback((next: Density) => update({ density: next }), [update]);
  const setRadius = useCallback((next: Radius) => update({ radius: next }), [update]);
  const setContrast = useCallback((next: ContrastMode) => update({ contrast: next }), [update]);
  const setChatStyle = useCallback((next: ChatStyle) => update({ chatStyle: next }), [update]);
  const applyServerThemePage = useCallback((serverPage: ThemePage) => {
    if (serverPage?.choice) setChoice(normalizeChoice(serverPage.choice));
  }, []);

  const value = useMemo<ThemeContextValue>(
    () => ({
      choice,
      scheme,
      density,
      radius,
      contrast,
      chatStyle,
      reducedMotion,
      setAppearance,
      setDensity,
      setRadius,
      setContrast,
      setChatStyle,
      setReducedMotion: setReducedMotionOverride,
      applyServerThemePage,
    }),
    [
      choice,
      scheme,
      density,
      radius,
      contrast,
      chatStyle,
      reducedMotion,
      setAppearance,
      setDensity,
      setRadius,
      setContrast,
      setChatStyle,
      applyServerThemePage,
    ],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

/** Reads the active design-system theme context. */
export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error("useTheme must be called inside a ThemeProvider");
  return ctx;
}
