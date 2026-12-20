import { ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { FieldLabel, InkPill, PageLightSwitch, TextLink, warmSurfaces } from "@/features/auth/WarmParts";
import { useTheme, type CastRole } from "@/theme";
import { EditorialHeading, FloatingTopBar, GlassCircle, GlassPill, Icon, TeammateAvatar, Text, WarmGlow, floatingTopInset } from "@/ui";

export interface PushPrimerProps {
  /** The computer this phone was just paired with, for the mint chip at the top; no chip without one. */
  pairedWith?: string | null;
  /** Shows the system's own ask (the push store's requestPermission). */
  onTurnOn: () => void;
  onNotNow: () => void;
  onBack?: () => void;
  /** While the system's ask is up. */
  busy?: boolean;
}

/** What the two sample notifications say: an illustration of the kind of push, under "What it looks like". */
const samples: readonly { role: CastRole; name: string; title: string; when: string; body: string; waiting: boolean }[] = [
  {
    role: "lead",
    name: "Your assistant",
    title: "Toronto trip is waiting",
    when: "now",
    body: "Pay $248 for the 8:05 AM flight? The fare is held until 6:00 PM.",
    waiting: true,
  },
  {
    role: "coder",
    name: "Coder",
    title: "Coder · Billing PR",
    when: "4m ago",
    body: "PR #418 is merged. All 38 checks passed on the first try.",
    waiting: false,
  },
];

/**
 * Just paired, before the system asks to send notifications: the mint "Paired with" chip, the lead with a bell, "Let me
 * tap you when it's *your turn.*", two sample notifications, and Turn on notifications (the system's ask) or Not now.
 * Presentational: whoever shows it decides when, and calls the push store.
 */
export function PushPrimer({ pairedWith, onTurnOn, onNotNow, onBack, busy = false }: PushPrimerProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const insets = useSafeAreaInsets();
  const top = floatingTopInset(insets.top, warm.circle);
  return (
    <View testID="push-primer" style={[styles.fill, { backgroundColor: surfaces.paper }]}>
      <WarmGlow />
      <ScrollView contentContainerStyle={{ flexGrow: 1, paddingTop: top, paddingHorizontal: 22, paddingBottom: insets.bottom + 18 }}>
        {pairedWith ? (
          <View style={styles.chipRow}>
            <View testID="push-primer-paired" style={[styles.chip, { backgroundColor: warm.mintBg, borderColor: warm.mintLine }]}>
              <View style={[styles.dot, { backgroundColor: warm.okDot }]} />
              <Text style={[styles.chipText, { color: warm.mintInk }]}>Paired with {pairedWith}</Text>
            </View>
          </View>
        ) : null}
        <View style={styles.bellWrap}>
          <View style={styles.face}>
            <TeammateAvatar role="lead" name="Your assistant" size={68} />
          </View>
          <View
            importantForAccessibility="no-hide-descendants"
            style={[styles.bell, { backgroundColor: warm.sunFill, borderColor: warm.sunLine }]}
          >
            <Icon name="notifications-outline" size={15} color={warm.waitingInk} />
          </View>
        </View>
        <EditorialHeading lead="Let me tap you when it’s" serif="your turn." breakBefore size={30} style={styles.heading} />
        <Text style={[styles.sub, { color: colors.textSecondary }]}>
          For approvals, choices, and replies in the chats you pick. Mute a chat or change it anytime in Settings.
        </Text>
        <FieldLabel>What it looks like</FieldLabel>
        <View style={styles.samples} accessible accessibilityLabel="Two sample notifications">
          {samples.map((s) => (
            <GlassPill key={s.title} style={styles.sample}>
              <View style={styles.sampleRow} importantForAccessibility="no-hide-descendants">
                <View style={styles.sampleFace}>
                  <TeammateAvatar role={s.role} name={s.name} size={34} />
                </View>
                <View style={styles.fill}>
                  <View style={styles.sampleHead}>
                    <View style={[styles.sampleTitleRow, styles.shrink]}>
                      {s.waiting ? <View style={[styles.dot, { backgroundColor: warm.sun }]} /> : null}
                      <Text numberOfLines={1} style={[styles.sampleTitle, styles.shrink, { color: colors.text }]}>
                        {s.title}
                      </Text>
                    </View>
                    <Text style={[styles.sampleWhen, { color: colors.textSecondary }]}>{s.when}</Text>
                  </View>
                  <Text style={[styles.sampleBody, { color: colors.text }]}>{s.body}</Text>
                </View>
              </View>
            </GlassPill>
          ))}
        </View>
        <View style={styles.grow} />
        <View style={styles.actions}>
          <InkPill testID="push-primer-turn-on" label="Turn on notifications" onPress={onTurnOn} loading={busy} />
          <TextLink testID="push-primer-not-now" label="Not now" onPress={onNotNow} />
        </View>
      </ScrollView>
      <FloatingTopBar
        ground={surfaces.paper}
        left={onBack ? <GlassCircle testID="push-primer-back" icon="chevron-back" label="Back" onPress={onBack} /> : null}
        right={<PageLightSwitch testID="push-primer-light" />}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
  grow: { flexGrow: 1, minHeight: 24 },
  chipRow: { flexDirection: "row" },
  chip: { flexDirection: "row", alignItems: "center", gap: 7, height: 30, paddingHorizontal: 12, borderRadius: 999, borderWidth: 1 },
  chipText: { fontSize: 13, fontWeight: "600" },
  dot: { width: 8, height: 8, borderRadius: 4 },
  bellWrap: { width: 76, height: 72, marginTop: 22 },
  face: { position: "absolute", left: -6, top: 0 },
  bell: {
    position: "absolute",
    right: -6,
    top: -4,
    width: 30,
    height: 30,
    borderRadius: 15,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  heading: { marginTop: 18 },
  sub: { fontSize: 15.5, lineHeight: 22.5, letterSpacing: -0.17, marginTop: 10 },
  samples: { gap: 10 },
  sample: { borderRadius: 22 },
  sampleRow: { flexDirection: "row", gap: 12, paddingVertical: 13, paddingHorizontal: 14 },
  sampleFace: { marginTop: 2 },
  sampleHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
  sampleTitleRow: { flexDirection: "row", alignItems: "center", gap: 6 },
  sampleTitle: { fontSize: 14.5, fontWeight: "600" },
  sampleWhen: { fontSize: 13.5 },
  sampleBody: { fontSize: 14.5, lineHeight: 20.3, marginTop: 3 },
  actions: { marginTop: 22, gap: 6 },
});
