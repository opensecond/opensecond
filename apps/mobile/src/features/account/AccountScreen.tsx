import { useAuth, useUser } from "@clerk/expo";
import { useIsFocused, useNavigation } from "@react-navigation/native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ActivityIndicator, Alert, Image, Linking, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { DirectoryError, preferredRelayUrl, type DirectoryMachine } from "@/account/directory";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { ChoiceRow, FieldLabel, FootNote, GroupCard, IconTile, PageLightSwitch, warmSurfaces } from "@/features/auth/WarmParts";
import { inBackground, logError } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { accountDirectory, liteStore, mobileTransport, sessionStore } from "@/services";
import { useSession } from "@/state/hooks";
import { queryKeys } from "@/state/query";
import { needsSignIn } from "@/state/session";
import { useTheme } from "@/theme";
import {
  EditorialHeading,
  ErrorState,
  FloatingTopBar,
  GlassCircle,
  GlassPill,
  Icon,
  Loading,
  Screen,
  Text,
  WarmGlow,
  floatingTopInset,
} from "@/ui";
import { AccountSignIn } from "./AccountSignIn";
import { computerLine, isHome } from "./computers";
import { deleteAccount, deleteConfirmationSteps } from "./deleteAccount";
import { onboardingSkipStore } from "./onboardingGate";

/** How often the list is asked for again while it is on screen: whether each machine is connected changes. */
const refreshMs = 30_000;

/**
 * The opensecond.ai account (ADR 0007, section 5): sign in or create an account, see the account's machines and whether
 * each is connected, unlink one, sign out, or delete the account. Only in builds with the account on. The account is the
 * source of truth for who may pair with its Homes: tapping a Home (or, on a phone not paired yet, the account's only
 * Home, at once) pairs this phone with it on the account, with no code. A Home that won't take the account (an older one)
 * falls back to the pairing screen, pinned to it, for a code or QR code.
 */
export function AccountScreen({ route, navigation }: RootScreenProps<"Account">) {
  const { isLoaded, isSignedIn } = useAuth();
  const needsPair = useSession(needsSignIn);
  const machinesPage = isLoaded && isSignedIn === true;
  // The account's computers float their chrome over the page (W9.5); sign-in keeps the stack's header.
  useLayoutEffect(() => navigation.setOptions({ headerShown: !machinesPage }), [navigation, machinesPage]);
  if (!isLoaded) return <Loading label="Reading your account…" />;
  if (isSignedIn) return <AccountMachines reason={route.params?.reason} />;
  return (
    <Screen scroll>
      <AccountSignIn
        reason={route.params?.reason}
        onSkipToPair={
          needsPair
            ? () => {
                onboardingSkipStore.getState().skip();
                navigation.goBack();
              }
            : undefined
        }
      />
    </Screen>
  );
}

/**
 * Signed in, "Where should OpenSecond live?": the account (and Switch, to sign out of it), the account's computers as
 * cards (online or when last seen, a Home's helpers, Open to connect this phone to it), ways to start somewhere new, and
 * the account's own sign-out and delete. Press and hold a computer to unlink it.
 */
function AccountMachines({ reason }: { reason?: "setupEnvironment" | "startLite" }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const insets = useSafeAreaInsets();
  const { getToken, signOut } = useAuth();
  const { user } = useUser();
  const client = useQueryClient();
  const navigation = useNavigation();
  const focused = useIsFocused();
  const paired = useSession((s) => s.machineId);
  const sessionStatus = useSession((s) => s.status);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const deletingRef = useRef(false);
  const directory = useMemo(() => accountDirectory(() => getToken({ template: "opensecond-directory" })), [getToken]);
  // The Home checks this token with the directory, so it is always a fresh one.
  const freshToken = useCallback(() => getToken({ template: "opensecond-directory", skipCache: true }), [getToken]);
  const pairing = useSession((s) => s.pairing);
  const connecting = useSession((s) => s.connectingTo);
  const autoTried = useRef(false);
  const machines = useQuery({
    queryKey: queryKeys.accountMachines,
    queryFn: () => directory!.machines(),
    enabled: directory !== null,
    // After a 429 or 503, nothing is asked again until its Retry-After has passed.
    refetchInterval: (query) =>
      focused && !deleting ? Math.max(refreshMs, waitLeft(query.state.error, query.state.errorUpdatedAt)) : false,
    // Asking again at once only helps when nothing answered; a refusal or a busy directory says so, and its retry waits.
    retry: (failures, error) => error instanceof DirectoryError && error.kind === "unreachable" && failures < 2,
  });
  const unlink = useMutation({
    mutationFn: (id: string) => directory!.unlink(id),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.accountMachines }),
  });
  const leave = useCallback(
    () =>
      inBackground(
        signOut().then(() => {
          client.removeQueries({ queryKey: queryKeys.accountMachines });
          if (sessionStore.getState().serverUrl === null) liteStore.getState().exitLiteMode();
        }),
        "AccountScreen: sign out",
      ),
    [signOut, client],
  );

  useEffect(() => {
    if (reason === "startLite" && sessionStatus !== "signedIn") {
      liteStore.getState().enterLiteMode();
    }
  }, [reason, sessionStatus]);

  // Keep the paired Home's relay route in sync with the regional gateway reported by the directory.
  useEffect(() => {
    if (!paired || !machines.data) return;
    const found = machines.data.find((m) => m.id === paired);
    if (!found) return;
    const target = preferredRelayUrl(found);
    if (target) {
      inBackground(mobileTransport.syncRelayUrl(found.id, target), "AccountScreen: sync relay url");
    }
  }, [paired, machines.data]);

  // The directory says the account's sign-in is over: sign out of the account (never of a machine). A busy directory
  // (429, 503) is only "try again later".
  const signedOutError = [machines.error, unlink.error].some((e) => e instanceof DirectoryError && e.kind === "signIn");
  useEffect(() => {
    if (signedOutError && !deleting) leave();
  }, [signedOutError, deleting, leave]);

  const confirmSignOut = () =>
    Alert.alert("Sign out of your account?", "This phone stops listing your devices. It stays paired with its Home computer.", [
      { text: "Cancel", style: "cancel" },
      { text: "Sign out", style: "destructive", onPress: leave },
    ]);
  const confirmUnlink = (machine: DirectoryMachine) =>
    Alert.alert(
      `Unlink ${machine.name}?`,
      "It leaves your account and can't use the account's relay. Devices paired with it stay paired, on its other routes.",
      [
        { text: "Cancel", style: "cancel" },
        { text: "Unlink", style: "destructive", onPress: () => unlink.mutate(machine.id) },
      ],
    );
  /** Pairs with a Home on the account; a Home that wants a code brings up the pairing screen, pinned to it. */
  const connect = useCallback(
    (machine: DirectoryMachine) => {
      const fromSignIn = needsSignIn(sessionStore.getState());
      inBackground(
        sessionStore
          .getState()
          .pairAccount(machine, freshToken)
          .then((outcome) => {
            if (outcome === "failed") {
              Alert.alert(`Not connected to ${machine.name}`, sessionStore.getState().pairError ?? "Try again.");
            } else if (fromSignIn && navigation.canGoBack()) {
              // Paired, the app opens on its own; wanting a code, the pairing screen is the one this was opened from.
              navigation.goBack();
            }
          }),
        "AccountScreen: pair with the account",
      );
    },
    [freshToken, navigation],
  );

  // A phone not paired yet, on an account with one Home: it connects to it at once, one try per visit.
  const homes = (machines.data ?? []).filter(isHome);
  const onlyHome = homes.length === 1 ? homes[0] : undefined;
  useEffect(() => {
    if (autoTried.current || onlyHome === undefined || sessionStatus !== "signedOut" || deleting) return;
    const session = sessionStore.getState();
    if (session.pairing || session.pin !== null) return;
    autoTried.current = true;
    connect(onlyHome);
  }, [onlyHome, sessionStatus, deleting, connect]);

  const pairWith = (machine: DirectoryMachine) => {
    if (machine.id === paired) {
      Alert.alert(`This phone uses ${machine.name}`, "It is paired with it already.");
      return;
    }
    const session = sessionStore.getState();
    if (isHome(machine)) {
      if (session.status !== "signedIn") {
        connect(machine);
        return;
      }
      Alert.alert(
        `Connect to ${machine.name}?`,
        `This phone signs out of the server it uses now, then connects to ${machine.name} with your account.`,
        [
          { text: "Cancel", style: "cancel" },
          {
            text: "Sign out and connect",
            onPress: () =>
              inBackground(
                session.signOut().then(() => connect(machine)),
                "AccountScreen: sign out to connect",
              ),
          },
        ],
      );
      return;
    }
    // A Device (a computer that joined a Home) is paired with as before: with a code or QR code from it.
    const pin = { id: machine.id, name: machine.name };
    if (session.status === "signedIn") {
      Alert.alert(
        `Pair with ${machine.name}?`,
        `This phone signs out of the server it uses now, then pairs with ${machine.name}, with a code or QR code from it.`,
        [
          { text: "Cancel", style: "cancel" },
          {
            text: "Sign out and pair",
            onPress: () => {
              session.pinMachine(pin);
              inBackground(session.signOut(), "AccountScreen: sign out to pair");
            },
          },
        ],
      );
      return;
    }
    // Signed out: pinning brings up the pairing screen (or goes back to it, when this screen was opened from there).
    const fromSignIn = needsSignIn(session);
    session.pinMachine(pin);
    if (fromSignIn) navigation.goBack();
  };

  const email = user?.primaryEmailAddress?.emailAddress;

  const runDelete = async () => {
    if (deletingRef.current) return;
    deletingRef.current = true;
    setDeleting(true);
    setDeleteError(null);
    const outcome = await deleteAccount({
      user,
      directory,
      knownMachines: machines.data,
      signOut,
      clearQueries: () => client.removeQueries({ queryKey: queryKeys.accountMachines }),
      clearLocalState: () => {
        if (sessionStore.getState().pin !== null) sessionStore.getState().pinMachine(null);
      },
      onUnlinkError: (id, cause) => logError(`AccountScreen: unlink ${id} before delete`, cause),
    });
    if (outcome.ok) {
      deletingRef.current = false;
      Alert.alert("Account deleted", "Your opensecond.ai account has been deleted.");
      return;
    }
    if (outcome.unlinkedIds.length > 0) {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.accountMachines }), "AccountScreen: refresh after failed delete");
    }
    setDeleteError(outcome.message);
    setDeleting(false);
    deletingRef.current = false;
  };

  const confirmDelete = () => {
    const steps = deleteConfirmationSteps({ email, directoryUnreachable: machines.isError });
    Alert.alert(steps.first.title, steps.first.message, [
      { text: "Cancel", style: "cancel" },
      {
        text: steps.first.confirmLabel,
        style: "destructive",
        onPress: () =>
          Alert.alert(steps.second.title, steps.second.message, [
            { text: "Cancel", style: "cancel" },
            {
              text: steps.second.confirmLabel,
              style: "destructive",
              onPress: () => inBackground(runDelete(), "AccountScreen: delete account"),
            },
          ]),
      },
    ]);
  };

  const list = machines.data ?? [];
  const fromSignIn = needsSignIn(sessionStore.getState());
  const top = floatingTopInset(insets.top, warm.circle);
  return (
    <View testID="account-computers" style={[styles.fill, { backgroundColor: surfaces.paper }]}>
      <WarmGlow />
      <ScrollView contentContainerStyle={{ paddingTop: top, paddingHorizontal: 20, paddingBottom: insets.bottom + 28 }}>
        <AccountChip email={email} image={user?.hasImage ? user.imageUrl : undefined} onSwitch={confirmSignOut} />
        <EditorialHeading lead="Where should OpenSecond" serif="live?" breakBefore size={30} style={styles.heading} />
        <Text style={[styles.sub, { color: colors.textSecondary }]}>
          Pick a computer already running your chats and memory, or start somewhere new.
        </Text>
        <FieldLabel>Your computers</FieldLabel>
        <View style={styles.list}>
          {list.map((machine) => (
            <ComputerCard
              key={machine.id}
              machine={machine}
              line={computerLine(machine, list, { paired, connecting })}
              home={isHome(machine)}
              connecting={connecting === machine.id}
              disabled={pairing}
              onOpen={() => pairWith(machine)}
              onUnlink={() => confirmUnlink(machine)}
            />
          ))}
          {machines.data?.length === 0 ? (
            <GroupCard testID="account-no-computers">
              <View style={styles.empty}>
                <IconTile icon="desktop-outline" />
                <View style={styles.fill}>
                  <Text style={[styles.cardTitle, { color: colors.text }]}>No computers yet</Text>
                  <Text style={[styles.cardLine, { color: colors.textSecondary }]}>
                    Add one from the desktop app, or with opensecond-server link.
                  </Text>
                </View>
              </View>
            </GroupCard>
          ) : null}
          {machines.isPending ? (
            <View style={styles.pending} accessible accessibilityLabel="Asking your account…">
              <ActivityIndicator color={colors.textSecondary} />
              <Text style={[styles.cardLine, { color: colors.textSecondary }]}>Asking your account…</Text>
            </View>
          ) : null}
        </View>
        {unlink.isError && !signedOutError ? (
          <Text variant="callout" tone="danger" accessibilityLiveRegion="polite" style={styles.said}>
            {`Not unlinked: ${unlink.error.message}`}
          </Text>
        ) : null}
        {machines.isError && !signedOutError ? (
          <ErrorState message={machines.error.message} onRetry={() => inBackground(machines.refetch(), "AccountScreen: refetch")} />
        ) : null}
        {list.length > 0 ? (
          <Text style={[styles.note, { color: colors.textTertiary }]}>
            Open a Home to connect this phone to it with your account: no code needed. An older Home still asks for a code or QR code from
            it. Press and hold a computer to unlink it.
          </Text>
        ) : null}
        <FieldLabel>Start somewhere new</FieldLabel>
        <GroupCard testID="account-start-new">
          {sessionStatus !== "signedIn" ? (
            <ChoiceRow
              first
              testID="account-lite"
              icon="sparkles-outline"
              title="Ember Lite on this phone"
              subtitle="Start now: notes and tasks here, a computer later"
              action="Start"
              onPress={() => liteStore.getState().enterLiteMode()}
            />
          ) : null}
          <ChoiceRow
            first={sessionStatus === "signedIn"}
            testID="account-download"
            icon="download-outline"
            title="Another computer"
            subtitle="Mac, Windows, or Linux"
            action="Get it"
            accessibilityLabel="Download OpenSecond for computer"
            onPress={() => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "AccountScreen: download")}
          />
          {fromSignIn && navigation.canGoBack() ? (
            <ChoiceRow
              testID="account-pair-code"
              icon="qr-code-outline"
              title="Pair with a code"
              subtitle="A self-hosted computer's QR code or address"
              action="Pair"
              onPress={() => {
                onboardingSkipStore.getState().skip();
                navigation.goBack();
              }}
            />
          ) : null}
        </GroupCard>
        <FieldLabel>Account</FieldLabel>
        <GroupCard testID="account-own">
          <ChoiceRow
            first
            testID="account-sign-out"
            icon="log-out-outline"
            title="Sign out of your account"
            subtitle="This phone stays paired with its Home computer"
            onPress={confirmSignOut}
            disabled={deleting}
          />
          <ChoiceRow
            testID="account-delete"
            icon="trash-outline"
            title={deleting ? "Deleting your account…" : "Delete account"}
            subtitle="Unlinks every device, then deletes the account"
            destructive
            onPress={confirmDelete}
            disabled={deleting}
          />
        </GroupCard>
        {deleteError ? (
          <Text variant="callout" tone="danger" accessibilityLiveRegion="polite" style={styles.said}>
            {deleteError}
          </Text>
        ) : null}
        <Text style={[styles.note, { color: colors.textTertiary }]}>
          Deleting your opensecond.ai account unlinks all connected devices from the directory and permanently deletes the account. Local
          data on your self-hosted devices stays on your computers.
        </Text>
        <View style={styles.foot}>
          <FootNote>Only your own devices can pair</FootNote>
        </View>
      </ScrollView>
      <FloatingTopBar
        ground={surfaces.paper}
        left={
          navigation.canGoBack() ? (
            <GlassCircle testID="account-back" icon="chevron-back" label="Back" onPress={() => navigation.goBack()} />
          ) : null
        }
        right={<PageLightSwitch testID="account-light" />}
      />
    </View>
  );
}

/** The account at the top: its picture (or a person), its address, and Switch, which signs out of it to sign in again. */
function AccountChip({ email, image, onSwitch }: { email: string | undefined; image: string | undefined; onSwitch: () => void }) {
  const { colors } = useTheme();
  const shown = email ?? "Signed in";
  return (
    <View style={styles.chipRow}>
      <GlassPill interactive style={styles.chip}>
        <Pressable
          testID="account-switch"
          onPress={onSwitch}
          accessibilityRole="button"
          accessibilityLabel={`${shown}. Switch account`}
          style={styles.chipInner}
        >
          {image ? (
            <Image source={{ uri: image }} style={styles.avatar} accessibilityIgnoresInvertColors />
          ) : (
            <View style={[styles.avatar, styles.avatarStandIn, { backgroundColor: colors.surfaceL3 }]}>
              <Icon name="person-outline" size={16} color={colors.textSecondary} />
            </View>
          )}
          <Text numberOfLines={1} style={[styles.chipEmail, { color: colors.text }]}>
            {shown}
          </Text>
          <Text style={[styles.chipEmail, { color: colors.textTertiary }]}>·</Text>
          <Text style={[styles.chipSwitch, { color: colors.text }]}>Switch</Text>
        </Pressable>
      </GlassPill>
    </View>
  );
}

/**
 * One of the account's computers as a card: its icon tile, its name with a green Online chip while it is connected, its
 * line (computerLine), and Open: an ink pill while it is online, an outline one while it is away. A tap anywhere opens it
 * (connects this phone to it); press and hold, or the screen reader's action, unlinks it.
 */
function ComputerCard({
  machine,
  line,
  home,
  connecting,
  disabled,
  onOpen,
  onUnlink,
}: {
  machine: DirectoryMachine;
  line: string;
  home: boolean;
  connecting: boolean;
  disabled: boolean;
  onOpen: () => void;
  onUnlink: () => void;
}) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const surfaces = warmSurfaces(theme);
  const online = machine.connected;
  return (
    <Pressable
      testID={`account-computer-${machine.id}`}
      onPress={onOpen}
      onLongPress={onUnlink}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={[machine.name, online ? "Online" : null, line].filter(Boolean).join(", ")}
      accessibilityHint="Opens it on this phone"
      accessibilityState={{ disabled, busy: connecting }}
      accessibilityActions={[{ name: "activate" }, { name: "unlink", label: `Unlink ${machine.name} from your account` }]}
      onAccessibilityAction={(event) => {
        if (event.nativeEvent.actionName === "unlink") onUnlink();
        else onOpen();
      }}
      style={({ pressed }) => [
        styles.computer,
        { backgroundColor: pressed ? colors.surfaceL3 : surfaces.card, borderColor: surfaces.hairline },
      ]}
    >
      <IconTile icon={home ? "desktop-outline" : "laptop-outline"} />
      <View style={styles.fill}>
        <View style={styles.nameRow}>
          <Text numberOfLines={1} style={[styles.cardTitle, styles.shrink, { color: colors.text }]}>
            {machine.name}
          </Text>
          {online ? (
            <View testID="account-computer-online" style={[styles.online, { backgroundColor: warm.mintBg, borderColor: warm.mintLine }]}>
              <View style={[styles.onlineDot, { backgroundColor: warm.okDot }]} />
              <Text style={[styles.onlineText, { color: warm.mintInk }]}>Online</Text>
            </View>
          ) : null}
        </View>
        <Text style={[styles.cardLine, { color: colors.textSecondary }]}>{line}</Text>
      </View>
      <View
        style={[
          styles.open,
          online ? { backgroundColor: colors.brand } : { borderWidth: 1, borderColor: surfaces.edge, backgroundColor: surfaces.card },
        ]}
      >
        {connecting ? (
          <ActivityIndicator color={online ? colors.onBrand : colors.text} />
        ) : (
          <Text style={[styles.openText, { color: online ? colors.onBrand : colors.text }]}>Open</Text>
        )}
      </View>
    </Pressable>
  );
}

/** How long a busy directory asked to be left alone, from when it said so; 0 when it didn't. */
function waitLeft(error: unknown, at: number): number {
  if (!(error instanceof DirectoryError) || error.kind !== "later" || error.retryAfter === undefined) return 0;
  return Math.max(0, at + error.retryAfter * 1000 - Date.now());
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
  heading: { marginTop: 18 },
  sub: { fontSize: 15.5, lineHeight: 22.5, letterSpacing: -0.17, marginTop: 10 },
  list: { gap: 10 },
  said: { marginTop: 8, marginHorizontal: 6 },
  note: { fontSize: 12.5, lineHeight: 17, marginTop: 8, marginHorizontal: 6 },
  foot: { marginTop: 28 },
  empty: { flexDirection: "row", alignItems: "center", gap: 13, padding: 14 },
  pending: { flexDirection: "row", alignItems: "center", gap: 10, padding: 14 },
  chipRow: { flexDirection: "row" },
  chip: { height: 38 },
  chipInner: { flex: 1, flexDirection: "row", alignItems: "center", gap: 9, paddingLeft: 4, paddingRight: 14 },
  avatar: { width: 30, height: 30, borderRadius: 15 },
  avatarStandIn: { alignItems: "center", justifyContent: "center" },
  chipEmail: { fontSize: 14, fontWeight: "500", flexShrink: 1 },
  chipSwitch: { fontSize: 14, fontWeight: "600" },
  computer: {
    flexDirection: "row",
    alignItems: "center",
    gap: 13,
    paddingVertical: 13,
    paddingLeft: 14,
    paddingRight: 13,
    borderRadius: 22,
    borderWidth: 1,
  },
  nameRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  cardTitle: { fontSize: 16, fontWeight: "600", letterSpacing: -0.32 },
  cardLine: { fontSize: 13, lineHeight: 17.5, marginTop: 2 },
  online: { flexDirection: "row", alignItems: "center", gap: 5, height: 20, paddingHorizontal: 8, borderRadius: 999, borderWidth: 1 },
  onlineDot: { width: 6, height: 6, borderRadius: 3 },
  onlineText: { fontSize: 11.5, fontWeight: "600" },
  open: { height: 36, minWidth: 70, paddingHorizontal: 16, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  openText: { fontSize: 14.5, fontWeight: "600", letterSpacing: -0.2 },
});
