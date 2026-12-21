import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as Clipboard from "expo-clipboard";
import { StatusBar } from "expo-status-bar";
import { useEffect, useRef, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { KeyboardStickyView } from "react-native-keyboard-controller";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { OWNER, type BrowserInfo, type BrowserInput } from "@/api";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { api } from "@/services";
import { usePrefs } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import { PillButton } from "@/features/needsYou/WaitingParts";
import {
  ActionSheet,
  FloatingTopBar,
  GlassCircle,
  GlassPill,
  Icon,
  TeammateAvatar,
  Text,
  TitleCapsule,
  floatingTopInset,
  type SheetAction,
} from "@/ui";
import { castRoleFor } from "@/ui/cast";
import { AddressRow, BrowserBar } from "./BrowserBar";
import { browserStatus, driverName, isMine, isUnclaimed, waitsOnYou } from "./browser";
import { useBrowserDevice } from "./browserDevice";
import { useBrowserInput } from "./useBrowserInput";
import { DriveKeys } from "./DriveKeys";
import { FileRequestNote } from "./FileRequestNote";
import { LiveView, type WebViewRef } from "./LiveView";
import { keyScript, pasteScript, resetZoomScript } from "./scripts";

const idle: BrowserInfo = { connected: false, url: "", title: "", control: "agent" };

/**
 * OpenSecond's browser, live: the whole screen of the Chrome on the server's machine, as a card under iOS 26's floating
 * chrome (back, the "● Live browser" capsule, who has it in a pill under them). While an agent drives you watch, its face
 * badged on the page; Take over gives you the mouse and keyboard and the agents wait; Give back ("Yes, continue") wakes
 * OpenSecond. What OpenSecond needs you to do shows at its foot, as a decision card.
 */
export function BrowserScreen({ navigation }: RootScreenProps<"Browser">) {
  const { colors, spacing, warm, scheme } = useTheme();
  const room = usePrefs((s) => s.room);
  const state = useOpenSecondState(room);
  const info = state.data?.browser ?? idle;
  const device = useBrowserDevice();
  const mine = isMine(info, device);
  const web = useRef<WebViewRef>(null);
  const [typing, setTyping] = useState(false);
  const [shortcuts, setShortcuts] = useState(false);
  const client = useQueryClient();
  const insets = useSafeAreaInsets();
  // The foot rides up with the keyboard, over the picture: the screen's own bottom inset is already under it.
  const keyboardOffset = { closed: 0, opened: insets.bottom };

  // Watching and driving get different passwords: a new session when that changes.
  const session = useQuery({
    queryKey: [...queryKeys.browserSession(device ?? ""), mine],
    queryFn: () => api.browser.session(device!),
    enabled: device !== null,
    retry: 1,
  });
  const input = useBrowserInput();
  const { mutate } = input;
  const act = (i: BrowserInput) => mutate(i);
  const takeOver = () => device && act({ kind: "takeover", device });

  // OpenSecond handed it over and none of your devices has it yet: this one, now it's open here. Only on opening, as in
  // the reference client: a handover that comes while you're watching waits for your Take over.
  const unclaimed = isUnclaimed(info);
  const loaded = state.data !== undefined;
  const checkedOnOpen = useRef(false);
  useEffect(() => {
    if (checkedOnOpen.current || !device || !loaded) return;
    checkedOnOpen.current = true;
    if (unclaimed) mutate({ kind: "takeover", device });
  }, [unclaimed, device, loaded, mutate]);

  const run = (script: string) => web.current?.injectJavaScript(script);
  const shortcutActions: SheetAction[] = [
    { label: "Find (Ctrl F)", icon: "search", onPress: () => run(keyScript("f", "KeyF", 70, { ctrl: true })) },
    { label: "Select all (Ctrl A)", icon: "scan-outline", onPress: () => run(keyScript("a", "KeyA", 65, { ctrl: true })) },
    { label: "Copy (Ctrl C)", icon: "copy-outline", onPress: () => run(keyScript("c", "KeyC", 67, { ctrl: true })) },
    { label: "Undo (Ctrl Z)", icon: "arrow-undo-outline", onPress: () => run(keyScript("z", "KeyZ", 90, { ctrl: true })) },
    { label: "Zoom in", icon: "add-circle-outline", onPress: () => run(keyScript("=", "Equal", 187, { ctrl: true })) },
    { label: "Zoom out", icon: "remove-circle-outline", onPress: () => run(keyScript("-", "Minus", 189, { ctrl: true })) },
    { label: "Whole page (undo pinch)", icon: "contract-outline", onPress: () => run(resetZoomScript) },
    {
      label: info.chromeUI ? "Hide Chrome's controls" : "Show Chrome's controls",
      icon: "browsers-outline",
      onPress: () => act({ kind: "chrome", show: !info.chromeUI }),
    },
  ];

  const status = browserStatus(info, device);
  const waiting = waitsOnYou(info, device);
  const live = info.connected && Boolean(session.data?.url);
  const driving = info.control !== OWNER && Boolean(info.driver);
  const who = driverName(info);
  const whoRole = castRoleFor({ name: who, lead: who === "OpenSecond" });
  const top = floatingTopInset(insets.top, warm.circle);

  return (
    <View style={[styles.fill, { backgroundColor: colors.background, paddingBottom: insets.bottom }]}>
      <StatusBar style={scheme === "dark" ? "light" : "dark"} />
      <View style={[styles.fill, { paddingTop: top }]}>
        <View style={styles.statusRow}>
          <StatusPill text={status.text} tone={status.tone} />
        </View>
        {/* The page as a card: its address row, then the live picture, with who drives it badged at its corner. */}
        <View
          style={[
            styles.pageLift,
            { borderRadius: PAGE_RADIUS, shadowColor: warm.glassShadow, shadowOpacity: scheme === "dark" ? 0.5 : 0.16 },
          ]}
        >
          <View
            testID="browser-page"
            style={[styles.page, { borderRadius: PAGE_RADIUS, borderColor: colors.borderHeavy, backgroundColor: colors.surfaceL2 }]}
          >
            <AddressRow info={info} mine={mine} act={act} />
            <View style={styles.fill}>
              <LiveView
                ref={web}
                session={session.data}
                failed={session.isError}
                onRetry={() => inBackground(session.refetch(), "BrowserScreen: refetch session")}
              />
              {driving ? (
                <View testID="browser-agent-badge" pointerEvents="none" style={styles.badge}>
                  <TeammateAvatar role={whoRole} name={who} size={18} />
                  <Text style={styles.badgeText}>{who}</Text>
                </View>
              ) : null}
            </View>
          </View>
        </View>
        {/* Everything at the foot (a refusal, the decision card, the typing row, the controls) stays above the keyboard,
            which would cover it otherwise: the field you type in would be out of sight. It rides over the picture instead
            of shrinking it, as a shorter view would have the stream resize the far screen. */}
        <KeyboardStickyView offset={keyboardOffset}>
          {input.error && (
            <Pressable
              onPress={() => input.reset()}
              accessibilityRole="button"
              accessibilityLabel={`${input.error.message}. Tap to hide.`}
              style={[
                styles.row,
                styles.footCard,
                { gap: spacing.sm, backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault, marginBottom: 0 },
              ]}
            >
              <Icon name="alert-circle" color={colors.danger} weight="duotone" />
              <Text variant="callout" tone="danger" style={styles.fill}>
                {input.error.message}
              </Text>
            </Pressable>
          )}
          {waiting || info.fileRequest ? (
            <View style={styles.foot}>
              {waiting && (
                <GlassPill testID="browser-ask" style={styles.ask}>
                  <View style={styles.askText}>
                    <TeammateAvatar role={whoRole} name={who} size={30} />
                    <Text style={[styles.fill, styles.askLine, { color: colors.text }]}>
                      <Text style={[styles.askLine, styles.bold]}>{`${who} paused.`}</Text>
                      {info.handoff ? ` ${info.handoff}` : " It handed you the browser."}
                    </Text>
                  </View>
                  <View style={styles.askActions}>
                    {/* Yours already: the one yes gives it back. Not yet: take it, or dismiss it without taking it first. */}
                    {mine ? (
                      <View style={styles.fill}>
                        <PillButton
                          label="Yes, continue"
                          height={46}
                          onPress={() => act({ kind: "handback" })}
                          accessibilityLabel={`Give back: ${who} continues`}
                        />
                      </View>
                    ) : (
                      <>
                        <View style={styles.fill}>
                          <PillButton
                            testID="browser-dismiss"
                            label="Dismiss"
                            variant="outline"
                            height={46}
                            disabled={input.isPending}
                            onPress={() => act({ kind: "handback" })}
                            accessibilityLabel={`Dismiss: gives the browser back to ${who}`}
                          />
                        </View>
                        <View style={styles.fill}>
                          <PillButton label="Take over" height={46} disabled={input.isPending} onPress={takeOver} />
                        </View>
                      </>
                    )}
                  </View>
                </GlassPill>
              )}
              {info.fileRequest && (
                <FileRequestNote
                  onSent={() =>
                    inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "BrowserScreen: invalidateQueries")
                  }
                />
              )}
            </View>
          ) : null}
          {typing && mine && (
            <View style={[styles.footCard, { padding: spacing.sm, backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
              <DriveKeys run={run} />
            </View>
          )}
          <BrowserBar
            info={info}
            mine={mine}
            act={act}
            onTakeOver={takeOver}
            primary={!waiting}
            typing={typing}
            onTyping={() => setTyping((t) => !t)}
            onPaste={() =>
              inBackground(
                Clipboard.getStringAsync().then((text) => text && run(pasteScript(text))),
                "BrowserScreen: getStringAsync",
              )
            }
            onShortcuts={() => setShortcuts(true)}
          />
        </KeyboardStickyView>
      </View>
      <ActionSheet visible={shortcuts} title="Shortcuts" actions={shortcutActions} onClose={() => setShortcuts(false)} />
      <FloatingTopBar
        testID="browser-top-bar"
        left={<GlassCircle icon="chevron-back" label="Close the browser" onPress={() => navigation.goBack()} />}
        center={
          <TitleCapsule
            title="Live browser"
            leading={<View style={[styles.dot, { backgroundColor: live ? warm.okDot : colors.textTertiary }]} />}
            accessibilityLabel={live ? "Live browser, live" : "Live browser"}
          />
        }
      />
    </View>
  );
}

/** The pill under the top bar that says who has the browser: sun-tinted while it waits on you, glass otherwise. */
function StatusPill({ text, tone }: { text: string; tone: "waiting" | "you" | "agent" | "idle" }) {
  const { colors, warm } = useTheme();
  const dot = tone === "waiting" ? warm.sun : tone === "you" ? warm.okDot : tone === "agent" ? warm.work : colors.textTertiary;
  const body = (
    <View style={styles.pillRow}>
      <View style={[styles.dot, { backgroundColor: dot }]} />
      <Text numberOfLines={1} style={[styles.pillText, { color: tone === "waiting" ? warm.sunInk : colors.text }]}>
        {text}
      </Text>
    </View>
  );
  if (tone === "waiting") {
    return (
      <View
        testID="browser-status"
        accessibilityLiveRegion="polite"
        style={[styles.pill, { backgroundColor: warm.sunFill, borderColor: warm.sunLine }]}
      >
        {body}
      </View>
    );
  }
  return (
    <GlassPill testID="browser-status" style={styles.glassPill}>
      {body}
    </GlassPill>
  );
}

/** The page card's corner. */
const PAGE_RADIUS = 26;

const styles = StyleSheet.create({
  fill: { flex: 1 },
  row: { flexDirection: "row", alignItems: "center" },
  statusRow: { alignItems: "center", marginTop: -4, marginBottom: 10 },
  pill: { height: 32, borderRadius: 999, borderWidth: 1, paddingHorizontal: 12, justifyContent: "center" },
  glassPill: { height: 32, paddingHorizontal: 12, justifyContent: "center" },
  pillRow: { flexDirection: "row", alignItems: "center", gap: 7 },
  pillText: { fontSize: 13, fontWeight: "600" },
  dot: { width: 8, height: 8, borderRadius: 4 },
  pageLift: { flex: 1, marginHorizontal: 14, shadowOffset: { width: 0, height: 14 }, shadowRadius: 22, elevation: 6 },
  page: { flex: 1, borderWidth: 1, overflow: "hidden" },
  badge: {
    position: "absolute",
    right: 10,
    bottom: 10,
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    height: 26,
    paddingLeft: 5,
    paddingRight: 10,
    borderRadius: 999,
    backgroundColor: "#1B1712",
  },
  badgeText: { fontSize: 13, fontWeight: "600", color: "#FFFFFF" },
  foot: { gap: 8, paddingHorizontal: 14, paddingTop: 12 },
  footCard: { marginHorizontal: 14, marginTop: 8, padding: 14, borderRadius: 22, borderWidth: 1 },
  ask: { borderRadius: PAGE_RADIUS, padding: 14, gap: 12 },
  askText: { flexDirection: "row", alignItems: "flex-start", gap: 10 },
  askLine: { fontSize: 14.5, lineHeight: 20 },
  bold: { fontWeight: "600" },
  askActions: { flexDirection: "row", alignItems: "center", gap: 8 },
});
