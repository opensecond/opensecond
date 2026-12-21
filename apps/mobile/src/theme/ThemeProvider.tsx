import { createContext, useContext, useEffect, useMemo, type ReactNode } from "react";
import { Appearance, Platform, StyleSheet, useColorScheme } from "react-native";
import type {
  Appearance as AppearanceChoice,
  ThemeChatStyle,
  ThemeChoice,
  ThemeContrastMode,
  ThemeDensity,
  ThemeFont,
  ThemePage,
  ThemeRadius,
} from "@/api";
import { builtInTheme, resolveThemeOptions } from "./builtIn";
import { paletteFrom, type Palette } from "./colors";
import { dividerWidthFor, radiusFor, spacingFor, typeFor, type RadiusScale, type SpacingScale, type TypeScale } from "./tokens";
import { WARM_PRESET, warmChrome, warmType, type WarmChrome } from "./warm";

export interface Theme {
  scheme: "light" | "dark";
  colors: Palette;
  spacing: SpacingScale;
  radius: RadiusScale;
  type: TypeScale;
  density: ThemeDensity;
  radiusStyle: ThemeRadius;
  font: ThemeFont;
  contrast: ThemeContrastMode;
  chatStyle: ThemeChatStyle;
  borderWidth: number;
  /** The sun, the cast and Liquid Glass's floating pills (warm.ts); the same in every look, so a face is always itself. */
  warm: WarmChrome;
}

export function themeFor(
  scheme: "light" | "dark",
  tokens: ThemePage["tokens"],
  choice?: Partial<ThemeChoice> | null,
  os = Platform.OS,
  hairline = StyleSheet.hairlineWidth,
): Theme {
  const options = resolveThemeOptions(choice);
  return {
    scheme,
    colors: paletteFrom(tokens[scheme], scheme, options.contrast, choice?.preset),
    spacing: spacingFor(options.density),
    radius: radiusFor(options.radius),
    type: warmType(typeFor(os, options.font), choice?.preset === WARM_PRESET),
    density: options.density,
    radiusStyle: options.radius,
    font: options.font,
    contrast: options.contrast,
    chatStyle: options.chatStyle,
    borderWidth: dividerWidthFor(options.contrast, hairline),
    warm: warmChrome(scheme),
  };
}

const ThemeContext = createContext<Theme>(themeFor("light", builtInTheme.tokens, builtInTheme.choice));

/**
 * OpenSecond's theme (its tokens and layout/typography choices, from the server or the built-in one) in the system's
 * light or dark, unless you picked one; native views (dialogs, the keyboard) follow too. A new choice shows at once, no
 * restart.
 */
export function ThemeProvider({
  appearance,
  tokens,
  choice,
  children,
}: {
  appearance: AppearanceChoice;
  tokens: ThemePage["tokens"];
  choice?: Partial<ThemeChoice> | null;
  children: ReactNode;
}) {
  useEffect(() => {
    Appearance.setColorScheme(appearance === "system" ? "unspecified" : appearance);
  }, [appearance]);
  const system = useColorScheme();
  const scheme = appearance === "system" ? (system === "dark" ? "dark" : "light") : appearance;
  const { density, radius: radiusStyle, font, contrast, chatStyle } = resolveThemeOptions(choice);
  const preset = choice?.preset;
  const theme = useMemo(
    () => themeFor(scheme, tokens, { preset, density, radius: radiusStyle, font, contrast, chatStyle }),
    [scheme, tokens, preset, density, radiusStyle, font, contrast, chatStyle],
  );
  return <ThemeContext.Provider value={theme}>{children}</ThemeContext.Provider>;
}

export function useTheme(): Theme {
  return useContext(ThemeContext);
}
