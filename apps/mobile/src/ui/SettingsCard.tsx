import { Children, Fragment, isValidElement, type ReactNode } from "react";
import { Pressable, StyleSheet, Switch, View, type StyleProp, type ViewStyle } from "react-native";
import { useTheme, type Palette } from "@/theme";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

/** The sand a search field and an icon tile are filled with: a shade off the paper in the Morning, the raised charcoal in the Evening. */
export function sandFill(scheme: "light" | "dark", colors: Pick<Palette, "background" | "surface">): string {
  return scheme === "dark" ? colors.surface : colors.background;
}

/** A section's label over a card: sentence case, 13pt 600 in the muted ink, and a faint note at its right ("2 apps"). */
export function SettingsLabel({ children, note, testID }: { children: string; note?: string | null; testID?: string }) {
  const { colors } = useTheme();
  return (
    <View testID={testID} accessibilityRole="header" style={styles.label}>
      <Text style={[styles.labelText, { color: colors.textSecondary }]}>{children}</Text>
      {note ? <Text style={[styles.labelNote, { color: colors.textTertiary }]}>{note}</Text> : null}
    </View>
  );
}

/**
 * A grouped card of the warm frames: white in the Morning, warm charcoal in the Evening, a hairline edge, rounded 20,
 * a hairline between its rows (`inset` from the left, or edge to edge).
 */
export function SettingsCard({
  children,
  inset = 0,
  style,
  testID,
}: {
  children: ReactNode;
  inset?: number;
  style?: StyleProp<ViewStyle>;
  testID?: string;
}) {
  const { colors, warm } = useTheme();
  const rows = Children.toArray(children).filter(isValidElement);
  if (rows.length === 0) return null;
  return (
    <View testID={testID} style={[styles.card, { backgroundColor: colors.surfaceL2, borderColor: warm.glassEdge }, style]}>
      {rows.map((row, i) => (
        <Fragment key={row.key ?? i}>
          {i > 0 ? <View style={[styles.line, { marginLeft: inset, backgroundColor: warm.glassEdge }]} /> : null}
          {row}
        </Fragment>
      ))}
    </View>
  );
}

/** The 32pt sand tile an icon sits in at a row's left (or a bigger one for an app). */
export function IconTile({ icon, size = 32, children }: { icon?: IconName; size?: number; children?: ReactNode }) {
  const { colors, scheme, warm } = useTheme();
  return (
    <View
      style={[
        styles.tile,
        {
          width: size,
          height: size,
          borderRadius: Math.round(size * 0.31),
          backgroundColor: sandFill(scheme, colors),
          borderColor: warm.glassEdge,
        },
      ]}
    >
      {children ?? (icon ? <Icon name={icon} size={Math.round(size * 0.53)} color={colors.text} /> : null)}
    </View>
  );
}

export interface SettingsRowProps {
  /** Its name (marked parts, from a search, as nested text). */
  title: ReactNode;
  subtitle?: string | null;
  /** Its glyph in a sand tile (`tile`), or bare in the muted ink (`plain`, the Profile page's rows). */
  icon?: IconName;
  /** Something else at the left instead: an app's tile, a room's badge. */
  leading?: ReactNode;
  /** A short value at the right, before the chevron: "9", "On", "10 PM–7 AM". */
  meta?: ReactNode;
  /** A switch, a button or a small control at the right. */
  trailing?: ReactNode;
  onPress?: () => void;
  /** The chevron of a row that opens a page (on by default when it opens one). */
  chevron?: boolean;
  variant?: "tile" | "plain";
  accessibilityLabel?: string;
  accessibilityHint?: string;
  testID?: string;
}

/**
 * A row of a grouped card: an icon in a sand tile, its title (600) with a muted line under it, then a value, a control or
 * the chevron at its right. The `plain` variant is the Profile page's: a bare muted glyph, a 500 title, no line.
 */
export function SettingsRow({
  title,
  subtitle,
  icon,
  leading,
  meta,
  trailing,
  onPress,
  chevron = onPress !== undefined,
  variant = "tile",
  accessibilityLabel,
  accessibilityHint,
  testID,
}: SettingsRowProps) {
  const { colors } = useTheme();
  const plain = variant === "plain";
  const label =
    accessibilityLabel ??
    (typeof title === "string" ? [title, subtitle, typeof meta === "string" ? meta : null].filter(Boolean).join(", ") : undefined);
  const body = (
    <>
      {leading ?? (icon ? plain ? <Icon name={icon} size={22} color={colors.textSecondary} /> : <IconTile icon={icon} /> : null)}
      <View style={styles.text}>
        <Text numberOfLines={1} style={[plain ? styles.plainTitle : styles.title, { color: colors.text }]}>
          {title}
        </Text>
        {subtitle ? (
          <Text numberOfLines={2} style={[styles.subtitle, { color: colors.textSecondary }]}>
            {subtitle}
          </Text>
        ) : null}
      </View>
      {meta !== undefined && meta !== null && meta !== "" ? (
        typeof meta === "string" || typeof meta === "number" ? (
          <Text
            numberOfLines={1}
            style={[plain ? styles.plainMeta : styles.meta, { color: plain ? colors.textTertiary : colors.textSecondary }]}
          >
            {meta}
          </Text>
        ) : (
          meta
        )
      ) : null}
      {trailing}
      {chevron ? <Icon name="chevron-forward" size={16} color={colors.textTertiary} /> : null}
    </>
  );
  const rowStyle = plain ? styles.plainRow : styles.row;
  if (!onPress)
    return (
      <View testID={testID} accessible={!trailing} accessibilityLabel={trailing ? undefined : label} style={rowStyle}>
        {body}
      </View>
    );
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityHint={accessibilityHint}
      style={({ pressed }) => [rowStyle, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
    >
      {body}
    </Pressable>
  );
}

/** The frames' on/off switch: green when on, a sand track when off. */
export function SettingsSwitch({
  value,
  onChange,
  label,
  disabled = false,
  testID,
}: {
  value: boolean;
  onChange: (on: boolean) => void;
  label: string;
  disabled?: boolean;
  testID?: string;
}) {
  const { colors, scheme, warm } = useTheme();
  const off = scheme === "dark" ? colors.controlEdge : colors.borderDefault;
  return (
    <Switch
      testID={testID}
      value={value}
      onValueChange={onChange}
      disabled={disabled}
      accessibilityLabel={label}
      trackColor={{ false: off, true: warm.okDot }}
      ios_backgroundColor={off}
      thumbColor="#FFFFFF"
    />
  );
}

const styles = StyleSheet.create({
  label: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    marginTop: 15,
    marginBottom: 7,
    paddingHorizontal: 6,
  },
  labelText: { fontSize: 13, lineHeight: 17, fontWeight: "600", letterSpacing: -0.07 },
  labelNote: { fontSize: 13, lineHeight: 17, fontWeight: "500" },
  card: { borderRadius: 20, borderWidth: 1, overflow: "hidden" },
  line: { height: 1 },
  tile: { alignItems: "center", justifyContent: "center", borderWidth: 1 },
  row: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 52, paddingHorizontal: 13, paddingVertical: 8 },
  plainRow: { flexDirection: "row", alignItems: "center", gap: 13, minHeight: 59, paddingLeft: 15, paddingRight: 14 },
  text: { flex: 1, minWidth: 0 },
  title: { fontSize: 15, lineHeight: 20, fontWeight: "600", letterSpacing: -0.27 },
  plainTitle: { fontSize: 16.5, lineHeight: 22, fontWeight: "500", letterSpacing: -0.33 },
  subtitle: { fontSize: 12.5, lineHeight: 17, marginTop: 1 },
  meta: { fontSize: 14, lineHeight: 19 },
  plainMeta: { fontSize: 15, lineHeight: 20 },
});
