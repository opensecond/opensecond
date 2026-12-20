import { useState } from "react";
import { Pressable, StyleSheet, TextInput, View } from "react-native";
import type { BrowserInfo, BrowserInput } from "@/api";
import { minTap, useTheme } from "@/theme";
import { ActionSheet, Button, Icon, Text, type IconName, type SheetAction } from "@/ui";
import { activeTab, address, addressParts, isSecure, site } from "./browser";

export interface BrowserBarProps {
  info: BrowserInfo;
  mine: boolean;
  act: (input: BrowserInput) => void;
  onTakeOver: () => void;
  /** While you drive: the keyboard row, the shortcuts. */
  typing: boolean;
  onTyping: () => void;
  onPaste: () => void;
  onShortcuts: () => void;
  /** Take over or Give back at its right; off while the decision card above it offers them. */
  primary?: boolean;
}

/**
 * The page card's address row, as the frames draw it: a lock (or a globe), the site in ink and the rest of the path
 * muted. While you drive a tap types a new address, and Reload sits at its right.
 */
export function AddressRow({ info, mine, act }: { info: BrowserInfo; mine: boolean; act: (input: BrowserInput) => void }) {
  const { colors, type } = useTheme();
  const [editing, setEditing] = useState(false);
  const [typed, setTyped] = useState("");
  const { host, rest } = addressParts(info);

  if (editing) {
    return (
      <View style={[styles.address, { borderBottomColor: colors.borderDefault }]}>
        <TextInput
          value={typed}
          onChangeText={setTyped}
          autoFocus
          selectTextOnFocus
          autoCapitalize="none"
          autoCorrect={false}
          keyboardType="url"
          returnKeyType="go"
          onSubmitEditing={() => {
            act({ kind: "go", url: typed });
            setEditing(false);
          }}
          placeholder="Search or enter website"
          placeholderTextColor={colors.textTertiary}
          accessibilityLabel="Address"
          style={[type.callout, styles.fill, styles.input, { color: colors.text }]}
        />
        <Button label="Cancel" variant="plain" onPress={() => setEditing(false)} />
      </View>
    );
  }
  return (
    <Pressable
      testID="browser-address"
      onPress={() => {
        setTyped(address(info));
        setEditing(true);
      }}
      disabled={!mine}
      accessibilityRole="button"
      accessibilityLabel={`Address ${site(info)}`}
      accessibilityHint={mine ? "Type an address" : undefined}
      style={[styles.address, { borderBottomColor: colors.borderDefault }]}
    >
      <Icon name={isSecure(info) ? "lock-closed-outline" : "globe-outline"} size={15} color={colors.textSecondary} />
      <Text numberOfLines={1} style={[styles.fill, styles.addressText, { color: colors.textSecondary }]}>
        <Text style={[styles.addressText, styles.host, { color: colors.text }]}>{host}</Text>
        {rest}
      </Text>
      {mine && <BarIcon icon="refresh" label="Reload" size={18} onPress={() => act({ kind: "reload" })} />}
    </Pressable>
  );
}

/** At the foot: back and forward, the keyboard row, paste, shortcuts and the tabs, then Take over or Give back. */
export function BrowserBar({ info, mine, act, onTakeOver, typing, onTyping, onPaste, onShortcuts, primary = true }: BrowserBarProps) {
  const { spacing } = useTheme();
  const [tabs, setTabs] = useState(false);

  const tabActions: SheetAction[] = [
    ...(info.tabs ?? []).map((t) => ({
      label: `${t.active ? "✓ " : ""}${t.title || t.url}`,
      icon: "browsers-outline" as const,
      onPress: () => act({ kind: "tab", id: t.id }),
    })),
    { label: "New tab", icon: "add", onPress: () => act({ kind: "newtab" }) },
    ...(activeTab(info)
      ? [
          {
            label: "Close this tab",
            icon: "close" as const,
            destructive: true,
            onPress: () => act({ kind: "closetab", id: activeTab(info)!.id }),
          },
        ]
      : []),
  ];

  return (
    <View style={[styles.row, { gap: spacing.xs, paddingHorizontal: 14, paddingTop: spacing.sm }]}>
      <BarIcon icon="chevron-back" label="Back" onPress={() => act({ kind: "back" })} disabled={!mine} />
      <BarIcon icon="chevron-forward" label="Forward" onPress={() => act({ kind: "forward" })} disabled={!mine} />
      <View style={styles.fill} />
      {mine && (
        <>
          <BarIcon
            icon={typing ? "chevron-down-circle-outline" : "keypad-outline"}
            label={typing ? "Hide the keyboard row" : "Type into the page"}
            onPress={onTyping}
          />
          <BarIcon icon="clipboard-outline" label="Paste from the phone" onPress={onPaste} />
          <BarIcon icon="options-outline" label="Shortcuts" onPress={onShortcuts} />
        </>
      )}
      <BarIcon icon="copy-outline" label={`Tabs, ${info.tabs?.length ?? 1}`} onPress={() => setTabs(true)} disabled={!mine} />
      {primary ? (
        <>
          <View style={styles.fill} />
          {mine ? (
            <Button label="Give back" icon="arrow-undo" onPress={() => act({ kind: "handback" })} />
          ) : (
            <Button label="Take over" icon="hand-left-outline" variant="secondary" onPress={onTakeOver} />
          )}
        </>
      ) : null}
      <ActionSheet visible={tabs} title="Tabs" actions={tabActions} onClose={() => setTabs(false)} />
    </View>
  );
}

function BarIcon({
  icon,
  label,
  onPress,
  disabled = false,
  size = 22,
}: {
  icon: IconName;
  label: string;
  onPress: () => void;
  disabled?: boolean;
  size?: number;
}) {
  const { colors } = useTheme();
  return (
    <Pressable
      onPress={onPress}
      disabled={disabled}
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled }}
      style={styles.icon}
    >
      <Icon name={icon} size={size} color={disabled ? colors.textTertiary : colors.text} />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  icon: { width: minTap - 4, height: minTap, alignItems: "center", justifyContent: "center" },
  address: { minHeight: 46, flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 14, borderBottomWidth: 1 },
  addressText: { fontSize: 14 },
  host: { fontWeight: "500" },
  input: { minHeight: 40 },
});
