import { useLayoutEffect, type ReactNode } from "react";
import { RefreshControl, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useTheme } from "@/theme";
import { FloatingTopBar, GlassCircle, Icon, TitleCapsule, floatingTopInset } from "@/ui";
import { sandFill } from "@/ui/SettingsCard";

/** Hides the navigation bar: a page with its own floating chrome draws its back circle and title capsule itself. */
export function useFloatingChrome(navigation: { setOptions: (options: { headerShown: boolean }) => void }) {
  useLayoutEffect(() => {
    navigation.setOptions({ headerShown: false });
  }, [navigation]);
}

/**
 * A page under iOS 26's floating chrome: its content scrolls under a veil of the paper, with the back circle, the title
 * capsule and a circle or switch at the right floating over it; `overlay` floats at its foot (the Profile page's capsule).
 */
export function FloatingPage({
  title,
  onBack,
  right,
  children,
  overlay,
  footSpace = 0,
  refreshing,
  onRefresh,
  testID,
}: {
  title: string;
  onBack: () => void;
  right?: ReactNode;
  children: ReactNode;
  overlay?: ReactNode;
  /** Room at the end of the content for what floats over its foot. */
  footSpace?: number;
  refreshing?: boolean;
  onRefresh?: () => void;
  testID?: string;
}) {
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const top = floatingTopInset(insets.top, warm.circle);
  const bottom = insets.bottom + 24 + footSpace;
  return (
    <View testID={testID} style={[styles.fill, { backgroundColor: colors.background }]}>
      <ScrollView
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentInsetAdjustmentBehavior="never"
        contentContainerStyle={{ paddingTop: top, paddingHorizontal: 16, paddingBottom: bottom }}
        scrollIndicatorInsets={{ top, bottom }}
        refreshControl={
          onRefresh ? <RefreshControl refreshing={refreshing ?? false} onRefresh={onRefresh} progressViewOffset={top} /> : undefined
        }
      >
        {children}
      </ScrollView>
      {overlay}
      <FloatingTopBar
        ground={colors.background}
        left={<GlassCircle testID={testID ? `${testID}-back` : undefined} icon="chevron-back" label="Back" onPress={onBack} />}
        center={<TitleCapsule title={title} testID={testID ? `${testID}-title` : undefined} />}
        right={right}
      />
    </View>
  );
}

/** The frames' search field: a sand field rounded 14 with the magnifier, a hairline edge, and the faint placeholder. */
export function SearchField({
  value,
  onChangeText,
  placeholder,
  accessibilityLabel,
  onSubmit,
  testID,
}: {
  value: string;
  onChangeText: (text: string) => void;
  placeholder: string;
  accessibilityLabel: string;
  onSubmit?: () => void;
  testID?: string;
}) {
  const { colors, scheme, warm } = useTheme();
  return (
    <View style={[styles.search, { backgroundColor: sandFill(scheme, colors), borderColor: warm.glassEdge }]}>
      <Icon name="search-outline" size={17} color={colors.textTertiary} />
      <TextInput
        testID={testID}
        value={value}
        onChangeText={onChangeText}
        placeholder={placeholder}
        placeholderTextColor={colors.textTertiary}
        accessibilityLabel={accessibilityLabel}
        autoCorrect={false}
        autoCapitalize="none"
        clearButtonMode="while-editing"
        returnKeyType="search"
        onSubmitEditing={onSubmit}
        style={[styles.input, { color: colors.text }]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  search: { flexDirection: "row", alignItems: "center", gap: 9, height: 44, borderRadius: 14, borderWidth: 1, paddingHorizontal: 13 },
  input: { flex: 1, fontSize: 15.5, paddingVertical: 0, height: 44 },
});
