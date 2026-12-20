import { useState, type ComponentRef, type ReactNode, type Ref } from "react";
import { ActivityIndicator, Pressable, StyleSheet, TextInput, View, type TextInputProps } from "react-native";
import { prefsStore } from "@/services";
import { monoFont, useTheme, type CastRole, type Theme } from "@/theme";
import { GlassPill, Icon, LightSwitch, TeammateAvatar, Text, type IconName } from "@/ui";

/**
 * The warm pairing and setup pages' shared pieces (welcome, scanner, pairing, the account's computers, the notification
 * ask): the light switch, the ink, outline and glass pills, the muted text link, the sand field, the cast and the note
 * at the foot of a page.
 */

/** The fills a warm setup page is drawn with: white paper (warm charcoal at night), white cards, sand fields, hairlines. */
export function warmSurfaces({ colors, scheme, warm }: Pick<Theme, "colors" | "scheme" | "warm">) {
  const dark = scheme === "dark";
  return {
    paper: warm.paper,
    card: colors.surfaceL2,
    /** A field's or a soft card's fill on the paper: the warm page tone in the Morning, a step up from it at night. */
    sand: dark ? colors.surface : colors.background,
    hairline: dark ? "rgba(255, 248, 235, 0.08)" : "rgba(28, 25, 23, 0.08)",
    /** An outline pill's edge, a shade stronger. */
    edge: dark ? "rgba(255, 248, 235, 0.14)" : "rgba(28, 25, 23, 0.14)",
  };
}

/** Morning or Evening, picked from the sun-and-moon switch: kept on this phone. */
export function pickLight(light: "light" | "dark") {
  prefsStore.getState().setLight(light === "dark" ? "evening" : "morning");
}

/** The sun-and-moon switch at a setup page's top right. */
export function PageLightSwitch({ testID }: { testID?: string }) {
  return <LightSwitch onPick={pickLight} testID={testID} />;
}

interface PillProps {
  label: string;
  onPress?: () => void;
  icon?: IconName;
  loading?: boolean;
  disabled?: boolean;
  /** 54 for a page's main action, 36 for a card's Open. */
  height?: number;
  accessibilityLabel?: string;
  testID?: string;
}

/** The neutral primary action: an ink pill (paper-white at night) with its words in the page's ground colour. */
export function InkPill({ label, onPress, icon, loading = false, disabled = false, height = 54, accessibilityLabel, testID }: PillProps) {
  const { colors } = useTheme();
  const inactive = disabled || loading;
  const small = height < 44;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={inactive}
      hitSlop={small ? 4 : 0}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled: inactive, busy: loading }}
      style={({ pressed }) => [
        styles.pill,
        { height, paddingHorizontal: small ? 16 : 22, backgroundColor: pressed && !inactive ? colors.brandPressed : colors.brand },
        inactive && styles.inactive,
      ]}
    >
      {loading ? (
        <ActivityIndicator color={colors.onBrand} />
      ) : (
        <>
          {icon ? <Icon name={icon} size={18} color={colors.onBrand} /> : null}
          <Text style={[small ? styles.smallLabel : styles.label, { color: colors.onBrand }]}>{label}</Text>
        </>
      )}
    </Pressable>
  );
}

/** A secondary action: a pill on the card's fill with a hairline edge. */
export function OutlinePill({
  label,
  onPress,
  icon,
  loading = false,
  disabled = false,
  height = 54,
  accessibilityLabel,
  testID,
}: PillProps) {
  const theme = useTheme();
  const { colors } = theme;
  const surfaces = warmSurfaces(theme);
  const inactive = disabled || loading;
  const small = height < 44;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={inactive}
      hitSlop={small ? 4 : 0}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled: inactive, busy: loading }}
      style={({ pressed }) => [
        styles.pill,
        {
          height,
          paddingHorizontal: small ? 16 : 20,
          backgroundColor: pressed && !inactive ? colors.surfaceL3 : surfaces.card,
          borderWidth: 1,
          borderColor: surfaces.edge,
        },
        inactive && styles.inactive,
      ]}
    >
      {loading ? (
        <ActivityIndicator color={colors.text} />
      ) : (
        <>
          {icon ? <Icon name={icon} size={18} color={colors.text} /> : null}
          <Text style={[small ? styles.smallLabel : styles.label, { color: colors.text }]}>{label}</Text>
        </>
      )}
    </Pressable>
  );
}

/** A floating glass action: Pair with QR or link on the welcome, Type address and code instead under the scanner. */
export function GlassButton({ label, onPress, icon, height = 54, disabled = false, accessibilityLabel, testID }: PillProps) {
  const { colors } = useTheme();
  return (
    <GlassPill interactive style={{ height, opacity: disabled ? 0.5 : 1 }}>
      <Pressable
        testID={testID}
        onPress={onPress}
        disabled={disabled}
        accessibilityRole="button"
        accessibilityLabel={accessibilityLabel ?? label}
        accessibilityState={{ disabled }}
        style={[styles.pill, styles.fill, { paddingHorizontal: 22 }]}
      >
        {icon ? <Icon name={icon} size={18} color={colors.text} /> : null}
        <Text style={[height < 52 ? styles.glassSmall : styles.label, { color: colors.text }]}>{label}</Text>
      </Pressable>
    </GlassPill>
  );
}

/** A quiet text action under the main one: "Type address and code", "Not now", "Use another server". */
export function TextLink({
  label,
  onPress,
  accessibilityLabel,
  testID,
}: {
  label: string;
  onPress: () => void;
  accessibilityLabel?: string;
  testID?: string;
}) {
  const { colors } = useTheme();
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      style={({ pressed }) => [styles.link, { opacity: pressed ? 0.6 : 1 }]}
    >
      <Text style={[styles.linkLabel, { color: colors.textSecondary }]}>{label}</Text>
    </Pressable>
  );
}

/** The small note at a setup page's foot, after a lock. */
export function FootNote({ children, icon = "lock-closed-outline" }: { children: string; icon?: IconName }) {
  const { colors } = useTheme();
  return (
    <View style={styles.note}>
      <Icon name={icon} size={13} color={colors.textTertiary} />
      <Text style={[styles.noteText, { color: colors.textTertiary }]}>{children}</Text>
    </View>
  );
}

/** A section's label over a list or a field: small, muted, sentence case. */
export function FieldLabel({ children }: { children: string }) {
  const { colors } = useTheme();
  return <Text style={[styles.fieldLabel, { color: colors.textSecondary }]}>{children}</Text>;
}

export interface SandFieldProps extends TextInputProps {
  ref?: Ref<ComponentRef<typeof TextInput>>;
  icon: IconName;
  /** Fixed-width, for an address or a code. */
  mono?: boolean;
}

/**
 * A setup page's text field: a sand capsule with its icon at the left; while it has the focus its edge turns to the sun
 * with a soft sun ring around it.
 */
export function SandField({ ref, icon, mono = false, style, onFocus, onBlur, ...rest }: SandFieldProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const [focused, setFocused] = useState(false);
  return (
    <View style={[styles.ring, { borderColor: focused ? "rgba(255, 184, 77, 0.16)" : "transparent" }]}>
      <View
        style={[
          styles.field,
          { backgroundColor: surfaces.sand, borderColor: focused ? warm.sunLine : surfaces.hairline, borderWidth: focused ? 1.5 : 1 },
        ]}
      >
        <Icon name={icon} size={17} color={colors.textSecondary} />
        <TextInput
          ref={ref}
          placeholderTextColor={colors.textTertiary}
          selectionColor={warm.sun}
          cursorColor={warm.sun}
          onFocus={(e) => {
            setFocused(true);
            onFocus?.(e);
          }}
          onBlur={(e) => {
            setFocused(false);
            onBlur?.(e);
          }}
          style={[
            styles.input,
            { color: colors.text },
            // Explicit spacing, as iOS reuses a text box's native view and would pass one field's spacing on to another.
            mono ? { fontFamily: monoFont, letterSpacing: 0.3 } : { letterSpacing: 0 },
            style,
          ]}
          {...rest}
        />
      </View>
    </View>
  );
}

/** Where each face of the welcome's cast sits in its 236 × 150 box (its disc's centre) and how big it is drawn. */
export const CAST_SPOTS: readonly { role: CastRole; name: string; x: number; y: number; size: number }[] = [
  { role: "scout", name: "Scout", x: 35, y: 98, size: 58 },
  { role: "coder", name: "Coder", x: 76, y: 46, size: 62 },
  { role: "guard", name: "Guard", x: 204, y: 109, size: 64 },
  { role: "everyday", name: "Everyday", x: 166, y: 45, size: 58 },
  // The lead last, so it is drawn in front of the others.
  { role: "lead", name: "Lead", x: 104, y: 88, size: 100 },
];

/** The welcome's cast: the lead large in front, the other four around it. One picture to a screen reader. */
export function CastCluster({ testID }: { testID?: string }) {
  return (
    <View testID={testID} accessible accessibilityRole="image" accessibilityLabel="Your five teammates" style={styles.cast}>
      {CAST_SPOTS.map((spot) => (
        <View
          key={spot.role}
          importantForAccessibility="no-hide-descendants"
          // A face's disc sits 4% below its box's centre (TeammateAvatar).
          style={{ position: "absolute", left: spot.x - spot.size / 2, top: spot.y - spot.size * 0.54 }}
        >
          <TeammateAvatar role={spot.role} name={spot.name} size={spot.size} />
        </View>
      ))}
    </View>
  );
}

/** A soft sand card: the guard's note when a server won't let this phone in, a pinned computer, a read that failed. */
export function SandCard({ children, testID }: { children: ReactNode; testID?: string }) {
  const theme = useTheme();
  const surfaces = warmSurfaces(theme);
  return (
    <View testID={testID} style={[styles.sandCard, { backgroundColor: surfaces.sand, borderColor: surfaces.hairline }]}>
      {children}
    </View>
  );
}

/** A white card that groups rows, a hairline between them: "Start somewhere new", "Other ways in", the account's own. */
export function GroupCard({ children, testID }: { children: ReactNode; testID?: string }) {
  const theme = useTheme();
  const surfaces = warmSurfaces(theme);
  return (
    <View testID={testID} style={[styles.group, { backgroundColor: surfaces.card, borderColor: surfaces.hairline }]}>
      {children}
    </View>
  );
}

/** A rounded tile holding a row's or a card's icon. */
export function IconTile({ icon, size = 42, color }: { icon: IconName; size?: number; color?: string }) {
  const theme = useTheme();
  const surfaces = warmSurfaces(theme);
  return (
    <View
      style={[
        styles.tile,
        {
          width: size,
          height: size,
          borderRadius: Math.round(size * 0.31),
          backgroundColor: surfaces.sand,
          borderColor: surfaces.hairline,
        },
      ]}
    >
      <Icon name={icon} size={size >= 40 ? 19 : 16} color={color ?? theme.colors.text} />
    </View>
  );
}

export interface ChoiceRowProps {
  icon: IconName;
  title: string;
  subtitle?: string;
  /** The muted word before the chevron at the right: "Set up", "Pair". */
  action?: string;
  onPress: () => void;
  /** The first row of its card: no hairline above it. */
  first?: boolean;
  destructive?: boolean;
  disabled?: boolean;
  accessibilityLabel?: string;
  testID?: string;
}

/** A row in a group card: its icon tile, a title over a muted line, and a muted action word and chevron at the right. */
export function ChoiceRow({
  icon,
  title,
  subtitle,
  action,
  onPress,
  first = false,
  destructive = false,
  disabled = false,
  accessibilityLabel,
  testID,
}: ChoiceRowProps) {
  const theme = useTheme();
  const { colors } = theme;
  const surfaces = warmSurfaces(theme);
  const ink = destructive ? colors.statusErrorText : colors.text;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? [title, subtitle].filter(Boolean).join(", ")}
      accessibilityState={{ disabled }}
      style={({ pressed }) => [
        styles.choice,
        {
          borderTopWidth: first ? 0 : 1,
          borderTopColor: surfaces.hairline,
          backgroundColor: pressed ? colors.surfaceL3 : "transparent",
          opacity: disabled ? 0.5 : 1,
        },
      ]}
    >
      <IconTile icon={icon} color={ink} />
      <View style={styles.fill}>
        <Text numberOfLines={1} style={[styles.choiceTitle, { color: ink }]}>
          {title}
        </Text>
        {subtitle ? <Text style={[styles.choiceSub, { color: colors.textSecondary }]}>{subtitle}</Text> : null}
      </View>
      <View style={styles.go}>
        {action ? <Text style={[styles.goLabel, { color: colors.textSecondary }]}>{action}</Text> : null}
        <Icon name="chevron-forward" size={15} color={colors.textSecondary} />
      </View>
    </Pressable>
  );
}

/** One way to fix a refusal, under the guard's note: a small icon tile, a bold line, how. */
export function FixRow({ icon, title, detail }: { icon: IconName; title: string; detail: string }) {
  const theme = useTheme();
  const { colors } = theme;
  const surfaces = warmSurfaces(theme);
  return (
    <View accessible accessibilityLabel={`${title}. ${detail}`} style={[styles.fix, { borderTopColor: surfaces.hairline }]}>
      <View
        style={[styles.tile, { width: 32, height: 32, borderRadius: 10, backgroundColor: surfaces.card, borderColor: surfaces.hairline }]}
      >
        <Icon name={icon} size={16} color={colors.text} />
      </View>
      <View style={styles.fill}>
        <Text style={[styles.fixTitle, { color: colors.text }]}>{title}</Text>
        <Text style={[styles.fixDetail, { color: colors.textSecondary }]}>{detail}</Text>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  group: { borderRadius: 22, borderWidth: 1, overflow: "hidden" },
  tile: { alignItems: "center", justifyContent: "center", borderWidth: 1 },
  choice: { flexDirection: "row", alignItems: "center", gap: 13, paddingVertical: 13, paddingLeft: 14, paddingRight: 13 },
  choiceTitle: { fontSize: 16, fontWeight: "600", letterSpacing: -0.32 },
  choiceSub: { fontSize: 13, lineHeight: 17.5, marginTop: 2 },
  go: { flexDirection: "row", alignItems: "center", gap: 3 },
  goLabel: { fontSize: 14 },
  fix: { flexDirection: "row", alignItems: "flex-start", gap: 12, paddingVertical: 12, borderTopWidth: 1 },
  fixTitle: { fontSize: 14.5, fontWeight: "600", letterSpacing: -0.2 },
  fixDetail: { fontSize: 13, lineHeight: 18, marginTop: 1 },
  pill: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 9, borderRadius: 999 },
  inactive: { opacity: 0.5 },
  label: { fontSize: 16.5, fontWeight: "600", letterSpacing: -0.3 },
  smallLabel: { fontSize: 14.5, fontWeight: "600", letterSpacing: -0.2 },
  glassSmall: { fontSize: 15.5, fontWeight: "600", letterSpacing: -0.28 },
  link: { minHeight: 40, alignItems: "center", justifyContent: "center", alignSelf: "stretch" },
  linkLabel: { fontSize: 15, fontWeight: "500", letterSpacing: -0.16, textAlign: "center" },
  note: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 7 },
  noteText: { fontSize: 12.5, letterSpacing: -0.14 },
  fieldLabel: { fontSize: 13, fontWeight: "600", letterSpacing: -0.07, marginHorizontal: 6, marginTop: 16, marginBottom: 7 },
  ring: { borderWidth: 4, borderRadius: 20, margin: -4 },
  field: { height: 52, borderRadius: 16, flexDirection: "row", alignItems: "center", gap: 10, paddingHorizontal: 15 },
  input: { flex: 1, fontSize: 16, height: 50, paddingVertical: 0 },
  cast: { width: 236, height: 150 },
  sandCard: { borderRadius: 22, borderWidth: 1, padding: 15, gap: 12 },
});
