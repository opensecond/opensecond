import { useNavigation } from "@react-navigation/native";
import * as Clipboard from "expo-clipboard";
import { useEffect, useRef, useState, type ComponentRef } from "react";
import { Linking, Platform, ScrollView, StyleSheet, View, type TextInput } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useStore } from "zustand";
import { useAccountAuth } from "@/account/accountStatus";
import { checkServerAddress } from "@/api";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { accountConfig } from "@/config/account";
import { linkErrorText, pairingLinkBase, parsePairingLink, type PairingLink } from "@/connect/pairingLink";
import {
  checkMobileEnvironmentSetup,
  checkMobileLiteStart,
  onboardingSkipStore,
  unpairedStartView,
  type UnpairedStartInput,
} from "@/features/account/onboardingGate";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { liteStore, sessionStore } from "@/services";
import type { PairRole } from "@/state/session";
import { useSession } from "@/state/hooks";
import { useTheme } from "@/theme";
import {
  FloatingTopBar,
  GlassCircle,
  Icon,
  KeyboardAvoider,
  LeftEdgeSwipeBack,
  TeammateAvatar,
  Text,
  WarmGlow,
  floatingTopInset,
} from "@/ui";
import { codeLength, formatCode, isComplete } from "./code";
import { Scanner } from "./Scanner";
import {
  CastCluster,
  ChoiceRow,
  FieldLabel,
  FixRow,
  FootNote,
  GlassButton,
  GroupCard,
  InkPill,
  OutlinePill,
  PageLightSwitch,
  SandCard,
  SandField,
  TextLink,
  warmSurfaces,
} from "./WarmParts";
import { serverLabel, welcomeLine } from "./welcome";

const unreachable = "Can't reach OpenSecond";

/** The note at the foot of the welcome and the pairing page. */
const privacyNote = "Only your own devices can pair";

/**
 * Pairing this phone with its server: the server's address and a one-time code from it, or its pairing link, scanned
 * with the app's own scanner or pasted. A phone the server won't let in (not on its network) is told so first, with how to
 * fix it; while the server doesn't require sign-in yet, you can say not now. With the account on, signing in connects this
 * phone to a Home of the account with no code (AccountScreen); a Home that wants a code anyway (an older one) is pinned
 * here, and the pairing must prove it is that one. The code and QR code stay for self-hosted computers without an account.
 */
export function SignInScreen() {
  return <PairingScreen role="server" />;
}

/**
 * Pairing with another server while signed in (Settings, Fallback server): a new server for this phone, the one it had
 * kept as its fallback ("switch"), or a fallback server beside it. Done, it goes back to Settings. Its chrome floats, so
 * RootStack hides the stack's header for it.
 */
export function AddServerScreen({ route, navigation }: RootScreenProps<"AddServer">) {
  return <PairingScreen role={route.params.role} onPaired={() => navigation.goBack()} onBack={() => navigation.goBack()} sheet />;
}

const headings: Record<PairRole, { title: string; detail: string }> = {
  server: {
    title: "Pair with your server",
    detail: "Scan its QR code, or type its address and a one-time code. Both are on your computer under Settings › Devices.",
  },
  switch: {
    title: "Move to a new server",
    detail:
      "Pair with the new server: scan its pairing QR code, or type its address and a one-time code from it. The server this phone has now stays as its fallback server, signed in, for when the new one stops answering.",
  },
  fallback: {
    title: "Add a fallback server",
    detail:
      "Pair with the server this phone goes to when its own stops answering: scan its pairing QR code, or type its address and a one-time code from it.",
  },
};

/** The gap over the floating bar in an iOS page sheet: the sheet starts below the status bar, so no safe area is left. */
const SHEET_TOP = 12;

interface PairingScreenProps {
  role: PairRole;
  onPaired?: () => void;
  onBack?: () => void;
  /** Shown as a page sheet over the app (AddServer), not as the whole screen. */
  sheet?: boolean;
}

function PairingScreen({ role, onPaired, onBack, sheet = false }: PairingScreenProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const insets = useSafeAreaInsets();
  const signIn = role === "server";
  const required = useSession((s) => s.required);
  const refused = useSession((s) => s.refused);
  const pairing = useSession((s) => s.pairing);
  const error = useSession((s) => s.pairError);
  const startError = useSession((s) => s.startError);
  const deviceName = useSession((s) => s.deviceName);
  const later = useSession((s) => s.signInLater);
  const kept = useSession((s) => s.serverUrl);
  const pin = useSession((s) => s.pin);
  const accountAuth = useAccountAuth();
  const skippedAccount = useStore(onboardingSkipStore, (s) => s.skipped);
  const navigation = useNavigation();
  // Another server starts from an empty address; sign-in from the one kept.
  const start = signIn ? (kept ?? "") : "";
  const [server, setServer] = useState(start);
  const [code, setCode] = useState("");
  const [name, setName] = useState(deviceName);
  const [scanning, setScanning] = useState(false);
  const [linkError, setLinkError] = useState<string | null>(null);
  const serverField = useRef<ComponentRef<typeof TextInput>>(null);

  // What an earlier pairing said belongs to that one.
  useEffect(() => {
    if (!signIn) sessionStore.setState({ pairError: null });
  }, [signIn]);

  const gate: UnpairedStartInput = {
    accountEnabled: accountConfig !== null,
    role,
    accountSignedIn: accountAuth.isSignedIn,
    skippedAccount,
    hasKeptServer: kept !== null,
    hasPinnedMachine: pin !== null,
    hasErrorOrRefusal: refused || startError !== null,
  };
  const view = unpairedStartView(gate);
  // Pairing reached from the welcome (by skipping the account) goes back to it.
  const backToWelcome = view === "pair" && skippedAccount && unpairedStartView({ ...gate, skippedAccount: false }) === "welcome";

  const openEnvironmentSetup = () => {
    const decision = checkMobileEnvironmentSetup({
      accountEnabled: accountConfig !== null,
      accountSignedIn: accountAuth.isSignedIn,
      skippedAccount,
    });
    if (decision.allowed) navigation.navigate(decision.screen);
    else if (decision.reason === "signInRequired") navigation.navigate(decision.screen, decision.params);
  };

  const skipToPair = () => onboardingSkipStore.getState().skip();

  const startMobileLite = () => {
    const decision = checkMobileLiteStart({
      accountEnabled: accountConfig !== null,
      accountSignedIn: accountAuth.isSignedIn,
    });
    if (decision.allowed) {
      liteStore.getState().enterLiteMode();
      return;
    }
    if (decision.reason === "signInRequired") {
      navigation.navigate(decision.screen, decision.params);
    }
  };

  const openDownloadUrl = () => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "SignInScreen: download");
  // The insets are the window's, the status bar's included, even in a sheet that starts below it.
  const insetTop = sheet && Platform.OS === "ios" ? SHEET_TOP : insets.top;
  const top = floatingTopInset(insetTop, warm.circle);

  if (view === "welcome") {
    return (
      <View testID="welcome" style={[styles.fill, { backgroundColor: surfaces.paper }]}>
        <WarmGlow />
        <ScrollView contentContainerStyle={{ flexGrow: 1, paddingTop: top + 28, paddingBottom: insets.bottom + 22, paddingHorizontal: 24 }}>
          <View style={styles.hero}>
            <CastCluster testID="welcome-cast" />
            <Text accessibilityRole="header" style={[styles.brand, { color: colors.text }]}>
              OpenSecond
            </Text>
            <Text style={[styles.lede, { color: colors.textSecondary }]}>
              Your quiet AI teammates, running on your own computer. Sign in to reach them anywhere, or pair this phone with a code.
            </Text>
            <Text style={[styles.hi, { color: colors.textSecondary }]}>{welcomeLine(new Date().getHours())}</Text>
          </View>
          <View style={styles.grow} />
          <View style={styles.actions}>
            <InkPill testID="welcome-sign-in" label="Sign in with opensecond.ai" onPress={openEnvironmentSetup} />
            <GlassButton
              testID="welcome-pair"
              label="Pair with QR or link"
              icon="qr-code-outline"
              onPress={() => {
                skipToPair();
                setScanning(true);
              }}
            />
            <View>
              <TextLink testID="welcome-type-code" label="Type address and code" onPress={skipToPair} />
              <TextLink
                testID="welcome-lite"
                label="No computer yet? Start on this phone"
                accessibilityLabel="No computer yet? Start in Ember Lite on this phone"
                onPress={startMobileLite}
              />
            </View>
          </View>
          <View style={styles.foot}>
            <FootNote>{privacyNote}</FootNote>
          </View>
        </ScrollView>
        <FloatingTopBar ground={surfaces.paper} right={<PageLightSwitch testID="welcome-light" />} />
      </View>
    );
  }

  const ready = server.trim() !== "" && isComplete(code);
  const address = checkServerAddress(server);
  const paired = (ok: boolean) => {
    if (ok) onPaired?.();
  };
  const pair = () => inBackground(sessionStore.getState().pair(code, name, server, role).then(paired), "SignInScreen: pair");
  const retry = () => inBackground(sessionStore.getState().start(), "SignInScreen: start");
  const pairLink = (link: PairingLink) => {
    setScanning(false);
    setLinkError(null);
    inBackground(sessionStore.getState().pairLink(link, name, role).then(paired), "SignInScreen: pair from a link");
  };
  /** A pairing link as text (pasted, or typed into the address): paired from at once, or why it can't be. */
  const readLink = (text: string) => {
    const parsed = parsePairingLink(text.trim());
    if (parsed.ok) pairLink(parsed.link);
    else setLinkError(linkErrorText(parsed.error));
  };
  const paste = async () => {
    const text = await Clipboard.getStringAsync();
    if (text.trim() === "") setLinkError("There's nothing to paste. Copy the pairing link first.");
    else readLink(text);
  };
  /**
   * The address field takes a pairing link too, typed or pasted: the text is always kept as it is typed, and once it
   * reads as a whole link the phone pairs from it. A link still being typed shows what it lacks.
   */
  const typeServer = (typed: string) => {
    setServer(typed);
    if (!typed.trim().startsWith(`${pairingLinkBase}#`)) {
      setLinkError(null);
      return;
    }
    const parsed = parsePairingLink(typed.trim());
    if (!parsed.ok) {
      setLinkError(linkErrorText(parsed.error));
      return;
    }
    setServer(start);
    pairLink(parsed.link);
  };
  /** Another server than the one that refused: the address is cleared and takes the focus. */
  const anotherServer = () => {
    setServer("");
    serverField.current?.focus();
  };
  const offNetwork = signIn && refused;
  // Refused, with nothing new typed in: Try again asks the kept server again; a whole address and code pair instead.
  const tryAgain = offNetwork && !ready;
  const back = onBack ?? (backToWelcome ? () => onboardingSkipStore.getState().reset() : undefined);
  const otherWays = signIn && (accountConfig !== null || !onPaired);
  return (
    <LeftEdgeSwipeBack enabled={!sheet && backToWelcome} onBack={() => onboardingSkipStore.getState().reset()} scrim>
      <View testID="pairing" style={[styles.fill, { backgroundColor: surfaces.paper }]}>
        <KeyboardAvoider>
          <ScrollView
            contentContainerStyle={{ flexGrow: 1, paddingTop: top, paddingBottom: insets.bottom + 24, paddingHorizontal: 22 }}
            scrollIndicatorInsets={{ top }}
            keyboardShouldPersistTaps="handled"
          >
            <Text accessibilityRole="header" style={[styles.h1, { color: colors.text }]}>
              {signIn && onPaired ? "Link a computer" : headings[role].title}
            </Text>
            <Text style={[styles.sub, { color: colors.textSecondary }]}>
              {signIn && onPaired
                ? "Pair this phone with your Home computer: scan its pairing QR code, paste a pairing link from it, or type its address and a code."
                : headings[role].detail}
            </Text>
            {signIn && pin ? <Pinned name={pin.name} /> : null}
            {signIn && startError ? <Unreadable reason={startError} onRetry={retry} /> : null}
            <View style={styles.scanRow}>
              <View style={styles.fill}>
                <OutlinePill
                  testID="pair-scan"
                  label="Scan QR code"
                  icon="qr-code-outline"
                  height={46}
                  onPress={() => setScanning(true)}
                  loading={pairing}
                />
              </View>
              <View style={styles.fill}>
                <OutlinePill
                  testID="pair-paste"
                  label="Paste link"
                  icon="clipboard-outline"
                  height={46}
                  accessibilityLabel="Paste a pairing link"
                  onPress={() => inBackground(paste(), "SignInScreen: paste")}
                  disabled={pairing}
                />
              </View>
            </View>
            {linkError ? (
              <Text variant="callout" tone="danger" accessibilityLiveRegion="polite" style={styles.said}>
                {linkError}
              </Text>
            ) : null}
            <FieldLabel>Server address</FieldLabel>
            <SandField
              ref={serverField}
              testID="pair-server"
              icon="server-outline"
              mono
              value={server}
              onChangeText={typeServer}
              placeholder="https://my-server:18990"
              autoCapitalize="none"
              autoCorrect={false}
              keyboardType="url"
              textContentType="URL"
              accessibilityLabel="Server address"
            />
            {address.ok && address.plain ? (
              <Text variant="footnote" tone="warning" accessibilityLiveRegion="polite" style={styles.said}>
                Not encrypted: plain http, so the code and the sign-in cross the network as they are. Only on your own network or VPN.
              </Text>
            ) : null}
            <FieldLabel>Pairing code</FieldLabel>
            <SandField
              testID="pair-code"
              icon="lock-closed-outline"
              mono
              value={code}
              onChangeText={(typed) => setCode(formatCode(typed))}
              placeholder="ABCD-EFGH"
              autoCapitalize="characters"
              autoCorrect={false}
              autoComplete="one-time-code"
              maxLength={codeLength + 1}
              returnKeyType="go"
              onSubmitEditing={ready ? pair : undefined}
              accessibilityLabel="Pairing code"
              style={styles.code}
            />
            <FieldLabel>This phone’s name</FieldLabel>
            <SandField
              testID="pair-name"
              icon="phone-portrait-outline"
              value={name}
              onChangeText={setName}
              placeholder={deviceName}
              accessibilityLabel="This phone's name in OpenSecond"
              maxLength={60}
            />
            <Text style={[styles.hint, { color: colors.textTertiary }]}>A code reads like ABCD-EFGH and works once, for 10 minutes.</Text>
            {error ? (
              <Text variant="callout" tone="danger" accessibilityLiveRegion="polite" style={styles.said}>
                {error === unreachable
                  ? `${unreachable} at ${server.trim()}. Is the address right, and is this phone on its network?`
                  : error}
              </Text>
            ) : null}
            {offNetwork ? <OffNetwork name={serverLabel(pin?.name, kept)} /> : null}
            <View style={styles.grow} />
            <View style={styles.bottom}>
              {tryAgain ? (
                <InkPill testID="pair-try-again" label="Try again" onPress={retry} />
              ) : (
                <InkPill testID="pair-submit" label="Pair" onPress={pair} disabled={!ready} loading={pairing} />
              )}
              {offNetwork ? <TextLink testID="pair-another-server" label="Use another server" onPress={anotherServer} /> : null}
              {!signIn || required || kept === null ? null : <TextLink testID="pair-later" label="Not now" onPress={later} />}
            </View>
            {otherWays ? (
              <>
                <FieldLabel>Other ways in</FieldLabel>
                <GroupCard testID="pair-other-ways">
                  {accountConfig ? (
                    accountAuth.isSignedIn ? (
                      <ChoiceRow
                        first
                        icon="person-circle-outline"
                        title="Connect with your account"
                        subtitle="Your Home computers, with no code"
                        action="Open"
                        onPress={() => navigation.navigate("Account")}
                      />
                    ) : (
                      <>
                        <ChoiceRow
                          first
                          icon="person-circle-outline"
                          title="Sign in or create account"
                          subtitle="Apple, Google, GitHub, or email"
                          action="Sign in"
                          onPress={() => navigation.navigate("Account")}
                        />
                        <ChoiceRow
                          icon="cloud-outline"
                          title="Set up an environment"
                          subtitle="Sign in required"
                          action="Set up"
                          onPress={openEnvironmentSetup}
                        />
                      </>
                    )
                  ) : null}
                  {!onPaired && accountConfig ? (
                    <ChoiceRow
                      icon="sparkles-outline"
                      title="Start on this phone"
                      subtitle="Ember Lite: notes and tasks now, a computer later"
                      action="Start"
                      onPress={startMobileLite}
                    />
                  ) : null}
                  {!onPaired ? (
                    <ChoiceRow
                      first={!accountConfig}
                      icon="download-outline"
                      title="Get OpenSecond for your computer"
                      subtitle="Mac, Windows, or Linux"
                      onPress={openDownloadUrl}
                    />
                  ) : null}
                </GroupCard>
              </>
            ) : null}
            {signIn ? (
              <View style={styles.foot}>
                <FootNote>{privacyNote}</FootNote>
              </View>
            ) : null}
          </ScrollView>
        </KeyboardAvoider>
        <FloatingTopBar
          ground={surfaces.paper}
          insetTop={insetTop}
          left={back ? <GlassCircle testID="pair-back" icon="chevron-back" label="Back" onPress={back} /> : null}
          right={<PageLightSwitch testID="pair-light" />}
        />
        <Scanner visible={scanning} onLink={pairLink} onClose={() => setScanning(false)} />
      </View>
    </LeftEdgeSwipeBack>
  );
}

/** A machine picked from the account: only it may answer this pairing. */
function Pinned({ name }: { name: string }) {
  const { colors } = useTheme();
  return (
    <View style={styles.card}>
      <SandCard testID="pair-pinned">
        <View style={styles.row}>
          <Icon name="desktop-outline" size={22} color={colors.text} />
          <Text style={[styles.cardTitle, styles.fill, { color: colors.text }]}>Pairing with {name}</Text>
        </View>
        <Text style={[styles.cardText, { color: colors.textSecondary }]}>
          Scan its QR code or type a code from it: the pairing must prove it is that device. A Home that takes your account connects with no
          code; one that doesn’t yet (an older version) still asks for one.
        </Text>
        <TextLink label="Pair with any device" onPress={() => sessionStore.getState().pinMachine(null)} />
      </SandCard>
    </View>
  );
}

/** Secure storage failed at start: what was kept can't be read now. Reading again often works (a locked phone unlocked). */
function Unreadable({ reason, onRetry }: { reason: string; onRetry: () => void }) {
  const { colors } = useTheme();
  return (
    <View style={styles.card}>
      <SandCard testID="pair-unreadable">
        <View style={styles.row}>
          <Icon name="warning-outline" size={20} color={colors.warning} />
          <Text style={[styles.cardText, styles.fill, { color: colors.text }]} accessibilityLiveRegion="polite">
            {reason} Try again, or pair this phone again.
          </Text>
        </View>
        <OutlinePill label="Try again" height={40} onPress={onRetry} />
      </SandCard>
    </View>
  );
}

/** The server let nothing through: this phone isn't on its network as its owner. The guard says so, with two fixes. */
function OffNetwork({ name }: { name: string }) {
  const { colors } = useTheme();
  return (
    <View style={styles.card}>
      <SandCard testID="pair-refused">
        <View style={styles.guard} accessible accessibilityLiveRegion="polite">
          <TeammateAvatar role="guard" name="Guard" size={46} />
          <View style={styles.fill}>
            <Text style={[styles.cardTitle, { color: colors.text }]}>{name} didn’t let this phone in</Text>
            <Text style={[styles.cardText, { color: colors.textSecondary }]}>
              It only lets in its owner’s devices on its own network. Nothing was shared.
            </Text>
          </View>
        </View>
        <View>
          <FixRow
            icon="radio-outline"
            title="Join the same network"
            detail="Connect this phone to the Wi-Fi (or the VPN) the server uses, as its owner, then try again."
          />
          <FixRow
            icon="globe-outline"
            title="Scan its QR code instead"
            detail="A pairing link from it can reach it through the relay, away from its network."
          />
        </View>
      </SandCard>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  grow: { flexGrow: 1, minHeight: 24 },
  hero: { alignItems: "center", paddingHorizontal: 10 },
  brand: { fontSize: 34, lineHeight: 40, fontWeight: "700", letterSpacing: -1.53, marginTop: 22, textAlign: "center" },
  lede: { fontSize: 16, lineHeight: 23.5, letterSpacing: -0.18, marginTop: 10, maxWidth: 300, textAlign: "center" },
  hi: { fontSize: 15, lineHeight: 21, letterSpacing: -0.16, marginTop: 22, maxWidth: 300, textAlign: "center" },
  actions: { gap: 12 },
  foot: { marginTop: 18 },
  h1: { fontSize: 28, lineHeight: 32, fontWeight: "600", letterSpacing: -1.06, marginTop: 6 },
  sub: { fontSize: 15, lineHeight: 21.75, letterSpacing: -0.16, marginTop: 6 },
  scanRow: { flexDirection: "row", gap: 10, marginTop: 18 },
  said: { marginTop: 8, marginHorizontal: 6 },
  code: { letterSpacing: 1.6 },
  hint: { fontSize: 12.5, lineHeight: 17, marginTop: 8, marginHorizontal: 6 },
  bottom: { marginTop: 22, gap: 6 },
  card: { marginTop: 18 },
  row: { flexDirection: "row", alignItems: "center", gap: 10 },
  guard: { flexDirection: "row", alignItems: "flex-start", gap: 12 },
  cardTitle: { fontSize: 15.5, fontWeight: "600", letterSpacing: -0.28 },
  cardText: { fontSize: 13.5, lineHeight: 19, marginTop: 3 },
});
