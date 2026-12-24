import { CameraView, useCameraPermissions, type BarcodeScanningResult } from "expo-camera";
import { useRef, useState } from "react";
import { Linking, Modal, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { linkErrorText, parsePairingLink, type PairingLink } from "@/connect/pairingLink";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { FloatingTopBar, GlassCircle, Icon, LeftEdgeSwipeBack, Text, TitleCapsule, floatingTopInset } from "@/ui";
import { GlassButton, InkPill, OutlinePill, PageLightSwitch, warmSurfaces } from "./WarmParts";

/**
 * The app's own QR scanner for pairing links (ADR 0007, section 1): the code is read here, never handed to the system,
 * so no other app can be given it. A QR code that isn't a pairing link is said so and scanning goes on.
 */
export function Scanner({ visible, onLink, onClose }: { visible: boolean; onLink: (link: PairingLink) => void; onClose: () => void }) {
  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      {visible ? <ScannerBody onLink={onLink} onClose={onClose} /> : null}
    </Modal>
  );
}

/** The corner brackets' places in the viewport: each a sun-coloured L, rounded at its corner. */
const brackets = [
  { key: "tl", left: 46, top: 58, borderRightWidth: 0, borderBottomWidth: 0, borderTopLeftRadius: 16 },
  { key: "tr", right: 46, top: 58, borderLeftWidth: 0, borderBottomWidth: 0, borderTopRightRadius: 16 },
  { key: "bl", left: 46, bottom: 58, borderRightWidth: 0, borderTopWidth: 0, borderBottomLeftRadius: 16 },
  { key: "br", right: 46, bottom: 58, borderLeftWidth: 0, borderTopWidth: 0, borderBottomRightRadius: 16 },
] as const;

/**
 * The scanner's page: a back circle, the "Scan to pair" capsule and the light switch floating at the top; the camera in a
 * rounded viewport with sun corner brackets and a glass "Hold steady" pill; where the code is on the computer; and a glass
 * capsule at the foot back to typing the address and code.
 */
function ScannerBody({ onLink, onClose }: { onLink: (link: PairingLink) => void; onClose: () => void }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const insets = useSafeAreaInsets();
  const [permission, ask] = useCameraPermissions();
  const [problem, setProblem] = useState<string | null>(null);
  // The camera reports the same code many times a second: one link is taken once, one bad code said once.
  const done = useRef(false);
  const lastBad = useRef<string | null>(null);

  const scanned = ({ data }: BarcodeScanningResult) => {
    if (done.current || data === lastBad.current) return;
    const parsed = parsePairingLink(data.trim());
    if (parsed.ok) {
      done.current = true;
      onLink(parsed.link);
      return;
    }
    lastBad.current = data;
    setProblem(linkErrorText(parsed.error));
  };

  const granted = permission?.granted === true;
  const top = floatingTopInset(insets.top, warm.circle);
  return (
    <LeftEdgeSwipeBack enabled onBack={onClose} scrim>
      <View testID="scanner" style={[styles.fill, { backgroundColor: surfaces.paper }]}>
        <ScrollView contentContainerStyle={{ paddingTop: top + 6, paddingHorizontal: 24, paddingBottom: insets.bottom + 110 }}>
          <View
            testID="scanner-viewport"
            style={[
              styles.viewport,
              { borderColor: surfaces.hairline, backgroundColor: granted ? "#1C1917" : surfaces.sand, shadowColor: warm.glassShadow },
            ]}
          >
            {granted ? (
              <>
                <CameraView
                  style={StyleSheet.absoluteFill}
                  facing="back"
                  barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
                  onBarcodeScanned={scanned}
                />
                {brackets.map(({ key, ...place }) => (
                  <View key={key} pointerEvents="none" style={[styles.bracket, { borderColor: warm.sun }, place]} />
                ))}
                <View pointerEvents="none" style={styles.scanLine}>
                  <Svg width="100%" height="100%">
                    <Defs>
                      <LinearGradient id="scan-line" x1="0" y1="0" x2="1" y2="0">
                        <Stop offset="0" stopColor={warm.sun} stopOpacity={0} />
                        <Stop offset="0.5" stopColor={warm.sun} stopOpacity={1} />
                        <Stop offset="1" stopColor={warm.sun} stopOpacity={0} />
                      </LinearGradient>
                    </Defs>
                    <Rect width="100%" height="100%" fill="url(#scan-line)" />
                  </Svg>
                </View>
                <View pointerEvents="none" style={styles.steady} accessibilityLiveRegion="polite">
                  <View style={[styles.dot, { backgroundColor: warm.sun }]} />
                  <Text style={styles.steadyText}>Hold steady · reading code</Text>
                </View>
              </>
            ) : (
              <View style={styles.ask}>
                <Icon name="qr-code-outline" size={44} color={colors.text} weight="duotone" />
                <Text align="center" style={[styles.askText, { color: colors.text }]}>
                  OpenSecond uses the camera only to read the pairing QR code. Nothing is recorded.
                </Text>
                {permission === null || permission.canAskAgain ? (
                  <InkPill
                    testID="scanner-allow"
                    label="Allow the camera"
                    height={46}
                    onPress={() => inBackground(ask(), "Scanner: ask for the camera")}
                  />
                ) : (
                  <>
                    <Text align="center" style={[styles.askText, { color: colors.textSecondary }]}>
                      The camera is off for OpenSecond. Turn it on in the system settings, or paste the link instead.
                    </Text>
                    <OutlinePill
                      testID="scanner-settings"
                      label="Open settings"
                      height={46}
                      onPress={() => inBackground(Linking.openSettings(), "Scanner: open settings")}
                    />
                  </>
                )}
              </View>
            )}
          </View>
          <View style={styles.words}>
            <Text accessibilityRole="header" style={[styles.h2, { color: colors.text }]}>
              Point at the code
            </Text>
            <Text style={[styles.how, { color: colors.textSecondary }]}>
              On your computer, open OpenSecond and go to{" "}
              <Text style={[styles.how, styles.bold, { color: colors.text }]}>Settings › Devices</Text>, then make a pairing code. A code
              works once, for 10 minutes.
            </Text>
            {problem ? (
              <Text variant="callout" tone="danger" align="center" accessibilityLiveRegion="polite" style={styles.problem}>
                {problem}
              </Text>
            ) : null}
          </View>
        </ScrollView>
        <View pointerEvents="box-none" style={[styles.alt, { bottom: insets.bottom + 18 }]}>
          <GlassButton
            testID="scanner-type-instead"
            label="Type address and code instead"
            icon="options-outline"
            height={48}
            onPress={onClose}
          />
        </View>
        <FloatingTopBar
          ground={surfaces.paper}
          left={<GlassCircle testID="scanner-back" icon="chevron-back" label="Back" onPress={onClose} />}
          center={<TitleCapsule title="Scan to pair" />}
          right={<PageLightSwitch testID="scanner-light" />}
        />
      </View>
    </LeftEdgeSwipeBack>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  viewport: {
    height: 380,
    borderRadius: 30,
    borderWidth: 1,
    overflow: "hidden",
    shadowOpacity: 0.3,
    shadowRadius: 22,
    shadowOffset: { width: 0, height: 18 },
    elevation: 8,
  },
  bracket: { position: "absolute", width: 44, height: 44, borderWidth: 4 },
  scanLine: { position: "absolute", left: 60, right: 60, top: 189, height: 2 },
  steady: {
    position: "absolute",
    bottom: 16,
    alignSelf: "center",
    height: 34,
    borderRadius: 999,
    paddingHorizontal: 14,
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    backgroundColor: "rgba(28, 25, 23, 0.55)",
    borderWidth: 1,
    borderColor: "rgba(255, 248, 235, 0.14)",
  },
  dot: { width: 8, height: 8, borderRadius: 4 },
  steadyText: { fontSize: 13.5, fontWeight: "600", color: "#F7F4EE" },
  ask: { flex: 1, alignItems: "center", justifyContent: "center", padding: 24, gap: 14 },
  askText: { fontSize: 15, lineHeight: 21 },
  words: { marginTop: 26, alignItems: "center" },
  h2: { fontSize: 24, lineHeight: 29, fontWeight: "600", letterSpacing: -0.72, textAlign: "center" },
  how: { fontSize: 15, lineHeight: 22, letterSpacing: -0.16, marginTop: 8, textAlign: "center" },
  bold: { fontWeight: "600", marginTop: 0 },
  problem: { marginTop: 12 },
  alt: { position: "absolute", left: 0, right: 0, alignItems: "center" },
});
