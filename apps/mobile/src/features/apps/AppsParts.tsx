import { Fragment, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Svg, { Path } from "react-native-svg";
import type { ConnectionView, SpaceView } from "@/api";
import { useTheme, warmChrome } from "@/theme";
import { Icon, TeammateAvatar, Text, type IconName } from "@/ui";
import { SettingsCard, SettingsSwitch } from "@/ui/SettingsCard";
import { accountsNote, appDot, appLine, connectionStatus, connectorIcon, localOnlyTag, type AppDot, type AppsSection } from "./model";

/** Two glass segments, the picked one raised white: "Yours 9 | Browse", each count muted after its name. */
export function Segments<T extends string>({
  options,
  value,
  onChange,
  accessibilityLabel,
  testID,
}: {
  options: readonly { value: T; label: string; count?: number | null }[];
  value: T;
  onChange: (value: T) => void;
  accessibilityLabel: string;
  testID?: string;
}) {
  const { colors, scheme, warm } = useTheme();
  const raised = scheme === "dark" ? colors.controlEdge : colors.surfaceL2;
  return (
    <View
      testID={testID}
      accessibilityRole="tablist"
      accessibilityLabel={accessibilityLabel}
      style={[styles.segs, { backgroundColor: warm.track }]}
    >
      {options.map((o) => {
        const on = o.value === value;
        return (
          <Pressable
            key={o.value}
            testID={testID ? `${testID}-${o.value}` : undefined}
            onPress={() => onChange(o.value)}
            accessibilityRole="tab"
            accessibilityState={{ selected: on }}
            accessibilityLabel={o.count != null ? `${o.label}, ${o.count}` : o.label}
            style={[styles.seg, on && [styles.segOn, { backgroundColor: raised, shadowColor: warm.glassShadow }]]}
          >
            <Text style={[styles.segText, { color: on ? colors.text : colors.textSecondary }]}>{o.label}</Text>
            {o.count != null ? (
              <Text style={[styles.segCount, { color: on ? colors.textSecondary : colors.textTertiary }]}>{o.count}</Text>
            ) : null}
          </Pressable>
        );
      })}
    </View>
  );
}

/** Text tabs ("By space  By app"): the picked one in ink with an ink underline, the other faint. */
export function TextTabs<T extends string>({
  options,
  value,
  onChange,
  accessibilityLabel,
}: {
  options: readonly { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  accessibilityLabel: string;
}) {
  const { colors } = useTheme();
  return (
    <View accessibilityRole="tablist" accessibilityLabel={accessibilityLabel} style={styles.tabs}>
      {options.map((o) => {
        const on = o.value === value;
        return (
          <Pressable
            key={o.value}
            testID={`apps-by-${o.value}`}
            onPress={() => onChange(o.value)}
            hitSlop={10}
            accessibilityRole="tab"
            accessibilityState={{ selected: on }}
            accessibilityLabel={o.label}
          >
            <Text style={[styles.tab, { color: on ? colors.text : colors.textTertiary, fontWeight: on ? "600" : "500" }]}>{o.label}</Text>
            {on ? <View testID={`apps-by-${o.value}-underline`} style={[styles.underline, { backgroundColor: colors.text }]} /> : null}
          </Pressable>
        );
      })}
    </View>
  );
}

/** An app's tile: a rounded square on the card with the app's glyph (`size` 42 on Yours, 36 on Browse). */
export function AppTile({ icon, size = 42 }: { icon: IconName; size?: number }) {
  const { colors, scheme, warm } = useTheme();
  return (
    <View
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
      <Icon name={icon} size={Math.round(size * 0.52)} color={colors.text} />
    </View>
  );
}

/** The 8pt dot at an app's right: green while it works, the sun while it waits on you, grey while it rests. */
export function StatusDot({ dot, testID }: { dot: AppDot; testID?: string }) {
  const { colors, warm } = useTheme();
  const color = dot === "waits" ? warm.sun : dot === "ok" ? warm.okDot : colors.textTertiary;
  const words = dot === "waits" ? "Waits on you" : dot === "ok" ? "Working" : "Resting";
  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={words}
      style={[styles.dot, { backgroundColor: color }]}
    />
  );
}

/** One app's row: its tile, its name (600) and a muted note ("· 2 accounts"), its line, and the status dot. */
function AppRow({
  icon,
  name,
  note,
  line,
  dot,
  testID,
}: {
  icon: IconName;
  name: string;
  note?: string | null;
  line: string;
  dot: AppDot;
  testID?: string;
}) {
  const { colors } = useTheme();
  return (
    <View
      testID={testID}
      style={styles.app}
      accessible
      accessibilityLabel={[name, note?.replace(/^· /, ""), line].filter(Boolean).join(", ")}
    >
      <AppTile icon={icon} />
      <View style={styles.appText}>
        <Text numberOfLines={1} style={[styles.appName, { color: colors.text }]}>
          {name}
          {note ? <Text style={[styles.appNote, { color: colors.textSecondary }]}>{` ${note}`}</Text> : null}
        </Text>
        <Text numberOfLines={1} style={[styles.appLine, { color: colors.textSecondary }]}>
          {line}
        </Text>
      </View>
      <StatusDot dot={dot} />
    </View>
  );
}

/** An app's accounts under its row, more than one: an inset sand table, each account and how it stands. */
function AccountsTable({ connections }: { connections: readonly ConnectionView[] }) {
  const { colors, warm } = useTheme();
  return (
    <View style={[styles.subs, { backgroundColor: colors.surfaceL3 }]}>
      {connections.map((c, i) => (
        <View
          key={c.id}
          accessible
          accessibilityLabel={`${c.account ?? c.label}, ${connectionStatus(c).text}`}
          style={[styles.sub, i > 0 && { borderTopWidth: 1, borderTopColor: warm.glassEdge }]}
        >
          <Text numberOfLines={1} style={[styles.subName, { color: colors.text }]}>
            {c.account ?? c.label}
          </Text>
          <Text numberOfLines={1} style={[styles.subState, { color: connectionStatus(c).waits ? warm.waitingInk : colors.textSecondary }]}>
            {connectionStatus(c).text}
          </Text>
        </View>
      ))}
    </View>
  );
}

/** A card of rows with a hairline between them that starts at the text, not the tile (the frames' inset rule). */
function InsetCard({ children, testID }: { children: ReactNode[]; testID?: string }) {
  const { warm } = useTheme();
  return (
    <SettingsCard testID={testID}>
      <View>
        {children.map((child, i) => (
          <Fragment key={i}>
            {i > 0 ? <View style={[styles.rule, { backgroundColor: warm.glassEdge }]} /> : null}
            {child}
          </Fragment>
        ))}
      </View>
    </SettingsCard>
  );
}

/** By app: one card, each app a row (its accounts counted after its name) and, with more than one, their table under it. */
export function AppsByApp({ sections }: { sections: readonly AppsSection[] }) {
  return (
    <InsetCard testID="apps-by-app-card">
      {sections.map((s) => (
        <View key={s.key}>
          <AppRow
            testID={`apps-app-${s.key}`}
            icon={connectorIcon(s.connections[0]?.connector ?? "", s.connections[0]?.kind)}
            name={s.title}
            note={accountsNote(s.connections.length)}
            line={appLine(s.connections)}
            dot={appDot(s.connections)}
          />
          {s.connections.length > 1 ? <AccountsTable connections={s.connections} /> : null}
        </View>
      ))}
    </InsetCard>
  );
}

/** By space: a card per Space under its name, each account a row with its own state. */
export function SpaceCard({ section }: { section: AppsSection }) {
  return (
    <InsetCard testID={`apps-${section.key}`}>
      {section.connections.map((c) => (
        <AppRow
          key={c.id}
          testID={`apps-row-${c.id}`}
          icon={connectorIcon(c.connector, c.kind)}
          name={c.label}
          note={c.account ? `· ${c.account}` : null}
          line={connectionStatus(c).text}
          dot={appDot([c])}
        />
      ))}
    </InsetCard>
  );
}

/** The guard's shield: white, edged and checked in the privacy wall's mint ink. */
function Shield({ size = 30 }: { size?: number }) {
  const ink = warmChrome("light").mintInk;
  return (
    <Svg width={size} height={size * 1.2} viewBox="-21 -24 42 50">
      <Path
        d="M0 -21L18 -14.5V0C18 12 10 19.5 0 24C-10 19.5 -18 12 -18 0V-14.5Z"
        fill="#FFFFFF"
        stroke={ink}
        strokeWidth={3.4}
        strokeLinejoin="round"
      />
      <Path d="M-7 1.5L-1.8 6.6L7.6 -4" fill="none" stroke={ink} strokeWidth={4} strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

/**
 * The privacy wall: a mint card with the guard and its shield, the private-chat apps you have, the lock and Local only,
 * what it means, and its switch (off, and saying so, on a server without it).
 */
export function PrivacyWall({
  title,
  localOnly,
  line,
  disabled,
  onChange,
}: {
  title: string;
  localOnly: boolean | null;
  line: string;
  disabled: boolean;
  onChange: (on: boolean) => void;
}) {
  const { colors, warm } = useTheme();
  return (
    <View testID="apps-privacy-wall" style={[styles.wall, { backgroundColor: warm.mintBg, borderColor: warm.mintLine }]}>
      <View style={styles.guard}>
        <TeammateAvatar role="guard" name="Your guard" size={78} />
        <View style={styles.shield} pointerEvents="none">
          <Shield />
        </View>
      </View>
      <View style={styles.wallText}>
        <Text numberOfLines={1} style={[styles.wallTitle, { color: colors.text }]}>
          {title}
        </Text>
        <View style={styles.wallTag}>
          <Icon name={localOnly ? "lock-closed-outline" : "cloud-outline"} size={14} color={warm.mintInk} />
          <Text style={[styles.wallTagText, { color: warm.mintInk }]}>{localOnlyTag(localOnly)}</Text>
        </View>
        <Text style={[styles.wallLine, { color: warm.mintSub }]}>{line}</Text>
      </View>
      <SettingsSwitch testID="apps-local-only" label="Local only" value={localOnly === true} disabled={disabled} onChange={onChange} />
    </View>
  );
}

/** Browse's row of an app you have: its tile, name and line, then ✓ Added in green, or Connect while it waits on you. */
export function BrowseRow({ section, onConnect }: { section: AppsSection; onConnect: () => void }) {
  const { colors } = useTheme();
  const waits = appDot(section.connections) === "waits";
  return (
    <View testID={`apps-browse-${section.key}`} style={styles.browse}>
      <AppTile icon={connectorIcon(section.connections[0]?.connector ?? "", section.connections[0]?.kind)} size={36} />
      <View style={styles.appText}>
        <Text numberOfLines={1} style={[styles.browseName, { color: colors.text }]}>
          {section.title}
        </Text>
        <Text numberOfLines={1} style={[styles.browseLine, { color: colors.textSecondary }]}>
          {appLine(section.connections)}
        </Text>
      </View>
      {waits ? (
        <Pressable
          testID={`apps-connect-${section.key}`}
          onPress={onConnect}
          accessibilityRole="button"
          accessibilityLabel={`Connect ${section.title}`}
          style={({ pressed }) => [
            styles.connect,
            { borderColor: colors.borderHeavy, backgroundColor: pressed ? colors.surfaceL3 : colors.surfaceL2 },
          ]}
        >
          <Text style={[styles.connectText, { color: colors.text }]}>Connect</Text>
        </Pressable>
      ) : (
        <View style={styles.added} accessible accessibilityLabel={`${section.title} added`}>
          <Icon name="checkmark" size={14} color={colors.statusSuccess} />
          <Text style={[styles.addedText, { color: colors.statusSuccess }]}>Added</Text>
        </View>
      )}
    </View>
  );
}

/** The Spaces opted in to external memory: a chip each, mint with a check when it is in. */
export function MemorySpaces({
  spaces,
  allowed,
  onToggle,
}: {
  spaces: readonly SpaceView[];
  allowed: readonly number[];
  onToggle: (space: number, on: boolean) => void;
}) {
  const { colors, warm } = useTheme();
  return (
    <View style={styles.spaces}>
      {spaces.map((s) => {
        const on = allowed.includes(s.id);
        return (
          <Pressable
            key={s.id}
            testID={`apps-memory-space-${s.id}`}
            onPress={() => onToggle(s.id, !on)}
            accessibilityRole="switch"
            accessibilityState={{ checked: on }}
            accessibilityLabel={`Share ${s.name}'s memory`}
            style={[styles.space, { borderColor: on ? warm.mintLine : warm.glassEdge, backgroundColor: on ? warm.mintBg : "transparent" }]}
          >
            {on ? <Icon name="checkmark" size={13} color={colors.statusSuccess} /> : null}
            <Text numberOfLines={1} style={[styles.spaceText, { color: on ? colors.statusSuccess : colors.textSecondary }]}>
              {s.name}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  segs: { flexDirection: "row", height: 46, padding: 4, borderRadius: 999 },
  seg: { flex: 1, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 7, borderRadius: 999 },
  segOn: { shadowOpacity: 0.18, shadowRadius: 8, shadowOffset: { width: 0, height: 2 }, elevation: 2 },
  segText: { fontSize: 15.5, lineHeight: 20, fontWeight: "600", letterSpacing: -0.17 },
  segCount: { fontSize: 15.5, lineHeight: 20, fontWeight: "500" },
  tabs: { flexDirection: "row", gap: 20, marginTop: 15, marginBottom: 11, marginHorizontal: 8 },
  tab: { fontSize: 14.5, lineHeight: 19 },
  underline: { position: "absolute", left: 0, right: 0, bottom: -4, height: 2, borderRadius: 2 },
  tile: { alignItems: "center", justifyContent: "center", borderWidth: 1 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  rule: { height: 1, marginLeft: 69 },
  app: { flexDirection: "row", alignItems: "center", gap: 13, height: 65, paddingLeft: 14, paddingRight: 15 },
  appText: { flex: 1, minWidth: 0 },
  appName: { fontSize: 16.5, lineHeight: 21, fontWeight: "600", letterSpacing: -0.33 },
  appNote: { fontWeight: "400" },
  appLine: { fontSize: 14, lineHeight: 19 },
  subs: { marginTop: -2, marginRight: 13, marginBottom: 13, marginLeft: 69, borderRadius: 14, paddingHorizontal: 13 },
  sub: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10, height: 37 },
  subName: { fontSize: 14.5, fontWeight: "500", flexShrink: 1 },
  subState: { fontSize: 14.5 },
  wall: {
    flexDirection: "row",
    alignItems: "center",
    gap: 13,
    marginTop: 14,
    paddingVertical: 16,
    paddingLeft: 12,
    paddingRight: 15,
    borderRadius: 24,
    borderWidth: 1,
  },
  guard: { width: 80, height: 80, alignItems: "center", justifyContent: "center" },
  shield: { position: "absolute", right: -4, bottom: -2 },
  wallText: { flex: 1, minWidth: 0 },
  wallTitle: { fontSize: 16.5, lineHeight: 21, fontWeight: "600", letterSpacing: -0.36 },
  wallTag: { flexDirection: "row", alignItems: "center", gap: 4, marginTop: 5 },
  wallTagText: { fontSize: 13.5, lineHeight: 18, fontWeight: "600" },
  wallLine: { fontSize: 14.5, lineHeight: 20, marginTop: 5 },
  browse: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 56, paddingHorizontal: 13 },
  browseName: { fontSize: 15, lineHeight: 20, fontWeight: "600", letterSpacing: -0.27 },
  browseLine: { fontSize: 13, lineHeight: 18 },
  connect: { height: 32, borderRadius: 999, paddingHorizontal: 14, borderWidth: 1, justifyContent: "center" },
  connectText: { fontSize: 13.5, fontWeight: "600" },
  added: { flexDirection: "row", alignItems: "center", gap: 5 },
  addedText: { fontSize: 13, fontWeight: "600" },
  spaces: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginTop: 12 },
  space: {
    flexGrow: 1,
    flexBasis: "30%",
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 6,
    height: 34,
    borderRadius: 12,
    borderWidth: 1,
    paddingHorizontal: 6,
  },
  spaceText: { fontSize: 13, fontWeight: "600", flexShrink: 1 },
});
