import { StyleSheet, View } from "react-native";
import Svg from "react-native-svg";
import type { ConnectionKind } from "@/api";
import { useTheme } from "@/theme";
import { Icon } from "@/ui";
import { appMark } from "../knownApps";
import { BRAND_MARKS, type BrandId } from "./brandMarks";

/** A brand's own logo, `size` points square: its brand colours, or `ink` for a one-colour mark. */
export function BrandLogo({ brand, size, ink }: { brand: BrandId; size: number; ink: string }) {
  const mark = BRAND_MARKS[brand];
  return (
    <Svg testID={`brand-${brand}`} width={size} height={size} viewBox={mark.viewBox}>
      {mark.draw(ink)}
    </Svg>
  );
}

/**
 * An app's tile, as Desktop's: its logo on a raised rounded square with a hairline edge (`size` 42 on Yours, 36 on
 * Browse), or an icon for one without a logo (your Mac, a model pool, an MCP server). The row beside it says its name.
 */
export function AppLogoTile({ connector, kind, size = 42 }: { connector: string; kind?: ConnectionKind; size?: number }) {
  const { colors, scheme, warm } = useTheme();
  const mark = appMark(connector, kind);
  const glyph = Math.round(size * 0.53);
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.tile,
        {
          width: size,
          height: size,
          borderRadius: Math.round(size * 0.31),
          backgroundColor: scheme === "dark" ? colors.surfaceL3 : colors.surfaceL2,
          borderColor: warm.glassEdge,
        },
      ]}
    >
      {mark.logo ? (
        <BrandLogo brand={mark.logo} size={glyph} ink={colors.text} />
      ) : (
        <Icon name={mark.icon} size={glyph} color={colors.text} />
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  tile: { alignItems: "center", justifyContent: "center", borderWidth: 1 },
});
