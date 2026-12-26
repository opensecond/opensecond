import { Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import Svg, { Path } from "react-native-svg";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Text } from "@/ui";
import type { DialAccountInfo, ShareableAccountOption, SpaceAccountView } from "./modelPickerDial";
import { accountKey } from "./modelPickerDial";

export interface ProviderAccountSheetProps {
  visible: boolean;
  mode: "accounts" | "add";
  agentName: string;
  accountView: SpaceAccountView;
  isDark: boolean;
  busy?: boolean;
  onClose: () => void;
  onPickAccount: (spaceId: number, selected: { device: string; instanceId: string } | null) => void;
  onSignInAccount: (account: DialAccountInfo) => void;
  onAddNewAccount: (spaceId: number) => void;
  onShareAccount: (spaceId: number, option: ShareableAccountOption) => void;
}

const SUN = "#FFB84D";
const SUN_INK = "#1B1712";

function CheckTick() {
  return (
    <View style={styles.tick}>
      <Svg width={14} height={14} viewBox="0 0 24 24" fill="none">
        <Path d="M5 12.5 9.5 17 19 7.5" stroke={SUN_INK} strokeWidth={3} strokeLinecap="round" strokeLinejoin="round" />
      </Svg>
    </View>
  );
}

/**
 * Pure sheet body rendered inside `ProviderAccountSheet` and directly in UI tests.
 * Covers single-Space selection, multi-Space grouped selection, signed-out inline Sign in,
 * and Add-provider-to-Space (`Sign in to an account` / `Share <Account>`).
 */
export function ProviderAccountSheetContent({
  mode,
  agentName,
  accountView,
  isDark,
  busy = false,
  onPickAccount,
  onSignInAccount,
  onAddNewAccount,
  onShareAccount,
}: Omit<ProviderAccountSheetProps, "visible" | "onClose">) {
  const ink = isDark ? "#F5F2EC" : "#1B1712";
  const muted = isDark ? "#B2ABA1" : "#645B50";
  const line = isDark ? "rgba(255, 248, 238, 0.1)" : "rgba(40, 28, 12, 0.09)";
  const well = isDark ? "rgba(255, 248, 238, 0.08)" : "rgba(40, 28, 12, 0.07)";
  const bar = isDark ? "rgba(245, 242, 236, 0.34)" : "rgba(27, 23, 18, 0.28)";

  if (mode === "add") {
    const space = accountView.targetSpace;
    return (
      <View testID="provider-add-sheet">
        <View style={[styles.grab, { backgroundColor: bar }]} />
        <Text accessibilityRole="header" style={[styles.title, { color: ink }]}>
          {`Add ${accountView.providerLabel} to ${space.name}`}
        </Text>
        <Text style={[styles.say, { color: muted }]}>{`${space.name} has no ${accountView.providerLabel} account yet.`}</Text>

        <Pressable
          testID="add-sheet-sign-in"
          disabled={busy}
          onPress={() => onAddNewAccount(space.id)}
          accessibilityRole="button"
          style={({ pressed }) => [styles.row, pressed && { opacity: 0.72 }]}
        >
          <View style={styles.rowText}>
            <Text style={[styles.rowTitle, { color: ink }]}>Sign in to an account</Text>
            <Text style={[styles.rowSub, { color: muted }]}>{`Only ${space.name} will use it`}</Text>
          </View>
        </Pressable>

        {accountView.shareableFromOtherSpaces.map((option) => (
          <Pressable
            key={accountKey(option.device, option.instanceId)}
            testID={`add-sheet-share-${option.name.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`}
            disabled={busy}
            onPress={() => onShareAccount(space.id, option)}
            accessibilityRole="button"
            style={({ pressed }) => [
              styles.row,
              { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: line },
              pressed && { opacity: 0.72 },
            ]}
          >
            <View style={styles.rowText}>
              <Text style={[styles.rowTitle, { color: ink }]}>{`Share ${option.name}`}</Text>
              <Text style={[styles.rowSub, { color: muted }]}>{`${space.name} chats will use it up too`}</Text>
            </View>
          </Pressable>
        ))}
      </View>
    );
  }

  const multi = accountView.multiSpace;
  return (
    <View testID="provider-account-sheet">
      <View style={[styles.grab, { backgroundColor: bar }]} />
      <Text accessibilityRole="header" style={[styles.title, { color: ink }]}>
        {multi ? `${accountView.providerLabel} accounts` : `${accountView.providerLabel} account`}
      </Text>
      <Text style={[styles.say, { color: muted }]}>
        {multi ? "Each Space only uses its own." : `When one runs out, ${agentName} uses another.`}
      </Text>

      {accountView.spaces.map((spaceGroup) => {
        const showAuto = spaceGroup.accounts.length > 1;
        const autoChecked = spaceGroup.pinnedKey === null;
        const autoSub = spaceGroup.activeAccount
          ? spaceGroup.pinnedKey
            ? "Picks one with room"
            : `On ${spaceGroup.activeAccount.name} now`
          : "None has room now";

        return (
          <View key={spaceGroup.spaceId} testID={`account-sheet-space-${spaceGroup.spaceId}`}>
            {multi ? <Text style={[styles.groupHeading, { color: muted }]}>{`${spaceGroup.spaceName} Space`}</Text> : null}

            <View accessibilityRole={showAuto ? "radiogroup" : undefined} accessibilityLabel={spaceGroup.spaceName}>
              {spaceGroup.accounts.length === 0 ? (
                <Pressable
                  testID={`account-sheet-add-${spaceGroup.spaceId}`}
                  disabled={busy}
                  onPress={() => onAddNewAccount(spaceGroup.spaceId)}
                  accessibilityRole="button"
                  style={({ pressed }) => [styles.row, pressed && { opacity: 0.72 }]}
                >
                  <View style={styles.rowText}>
                    <Text style={[styles.rowTitle, { color: ink }]}>{`Add ${accountView.providerLabel} to ${spaceGroup.spaceName}`}</Text>
                    <Text
                      style={[styles.rowSub, { color: muted }]}
                    >{`Sign in to use ${accountView.providerLabel} in ${spaceGroup.spaceName}`}</Text>
                  </View>
                </Pressable>
              ) : null}

              {showAuto ? (
                <Pressable
                  testID={`account-option-${spaceGroup.spaceId}-auto`}
                  disabled={busy}
                  onPress={() => onPickAccount(spaceGroup.spaceId, null)}
                  accessibilityRole="radio"
                  accessibilityState={{ checked: autoChecked }}
                  style={({ pressed }) => [styles.row, pressed && { opacity: 0.72 }]}
                >
                  <View style={styles.rowText}>
                    <Text style={[styles.rowTitle, { color: ink }]}>Automatic</Text>
                    <Text style={[styles.rowSub, { color: muted }]}>{autoSub}</Text>
                  </View>
                  {autoChecked ? <CheckTick /> : null}
                </Pressable>
              ) : null}

              {spaceGroup.accounts.map((acct, index) => {
                const key = accountKey(acct.device, acct.instanceId);
                const checked = spaceGroup.pinnedKey === key;
                const needsTopRule = showAuto || index > 0;
                const ruleStyle = needsTopRule ? { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: line } : undefined;

                if (acct.signedOut) {
                  return (
                    <View key={key} testID={`account-option-signed-out-${index}`} style={[styles.row, ruleStyle]}>
                      <View style={styles.rowText}>
                        <Text numberOfLines={1} style={[styles.rowTitle, { color: ink }]}>
                          {acct.name}
                        </Text>
                        <Text style={[styles.rowSub, { color: muted }]}>Signed out</Text>
                      </View>
                      <Pressable
                        testID={`account-signin-pill-${index}`}
                        disabled={busy}
                        onPress={() => onSignInAccount(acct)}
                        accessibilityRole="button"
                        accessibilityLabel={`Sign in to ${acct.name}`}
                        style={({ pressed }) => [styles.pill, { backgroundColor: well }, pressed && { opacity: 0.72 }]}
                      >
                        <Text style={[styles.pillText, { color: ink }]}>Sign in</Text>
                      </Pressable>
                    </View>
                  );
                }

                if (spaceGroup.accounts.length < 2) {
                  return (
                    <View key={key} testID={`account-option-single-${spaceGroup.spaceId}`} style={[styles.row, ruleStyle]}>
                      <View style={styles.rowText}>
                        <Text numberOfLines={1} style={[styles.rowTitle, { color: ink }]}>
                          {acct.name}
                        </Text>
                        <Text style={[styles.rowSub, { color: muted }]}>{acct.roomLabel}</Text>
                      </View>
                    </View>
                  );
                }

                return (
                  <Pressable
                    key={key}
                    testID={`account-option-${spaceGroup.spaceId}-${index}`}
                    disabled={busy}
                    onPress={() => onPickAccount(spaceGroup.spaceId, { device: acct.device, instanceId: acct.instanceId })}
                    accessibilityRole="radio"
                    accessibilityState={{ checked }}
                    style={({ pressed }) => [styles.row, ruleStyle, pressed && { opacity: 0.72 }]}
                  >
                    <View style={styles.rowText}>
                      <Text numberOfLines={1} style={[styles.rowTitle, { color: ink }]}>
                        {acct.name}
                      </Text>
                      <Text style={[styles.rowSub, { color: muted }]}>{acct.roomLabel}</Text>
                    </View>
                    {checked ? <CheckTick /> : null}
                  </Pressable>
                );
              })}
            </View>
          </View>
        );
      })}
    </View>
  );
}

/** Modal bottom sheet wrapping `ProviderAccountSheetContent` with scrim dismiss. */
export function ProviderAccountSheet({ visible, onClose, isDark, ...rest }: ProviderAccountSheetProps) {
  const insets = useSafeAreaInsets();
  const sheetBg = isDark ? "#211E1B" : "#FFFFFF";
  const scrim = isDark ? "rgba(0, 0, 0, 0.6)" : "rgba(40, 28, 12, 0.34)";

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={onClose}>
      <View style={styles.backdrop}>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Close sheet"
          onPress={onClose}
          style={[styles.scrim, { backgroundColor: scrim }]}
        />
        <View style={[styles.sheet, { backgroundColor: sheetBg, paddingBottom: Math.max(insets.bottom, 20) + 14 }]}>
          <ScrollView bounces={false} showsVerticalScrollIndicator={false}>
            <ProviderAccountSheetContent isDark={isDark} {...rest} />
          </ScrollView>
        </View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: {
    flex: 1,
    justifyContent: "flex-end",
  },
  scrim: {
    ...StyleSheet.absoluteFill,
  },
  sheet: {
    maxHeight: "88%",
    borderTopLeftRadius: 30,
    borderTopRightRadius: 30,
    paddingTop: 10,
    overflow: "hidden",
  },
  grab: {
    width: 38,
    height: 5,
    borderRadius: 9,
    alignSelf: "center",
    marginBottom: 16,
  },
  title: {
    fontSize: 21,
    lineHeight: 26,
    fontWeight: "600",
    letterSpacing: -0.6,
    paddingHorizontal: 24,
  },
  say: {
    fontSize: 15,
    lineHeight: 20,
    paddingHorizontal: 24,
    paddingTop: 4,
    paddingBottom: 10,
  },
  groupHeading: {
    fontSize: 13.5,
    lineHeight: 18,
    fontWeight: "600",
    paddingHorizontal: 24,
    paddingTop: 14,
    paddingBottom: 2,
  },
  row: {
    minHeight: 62,
    paddingHorizontal: 24,
    paddingVertical: 10,
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
  },
  rowText: {
    flex: 1,
    minWidth: 0,
  },
  rowTitle: {
    fontSize: 16.5,
    lineHeight: 22,
    fontWeight: "600",
  },
  rowSub: {
    fontSize: 14,
    lineHeight: 19,
    marginTop: 2,
  },
  tick: {
    width: 24,
    height: 24,
    borderRadius: 12,
    backgroundColor: SUN,
    alignItems: "center",
    justifyContent: "center",
  },
  pill: {
    minHeight: 44,
    paddingHorizontal: 16,
    borderRadius: 999,
    alignItems: "center",
    justifyContent: "center",
  },
  pillText: {
    fontSize: 14.5,
    lineHeight: 19,
    fontWeight: "600",
  },
});
