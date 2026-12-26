// License: PolyForm-Noncommercial-1.0.0

import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { RootScreenProps } from "@/navigation/types";
import { useTheme } from "@/theme";
import { FloatingTopBar, GlassCircle, GlassPill, Icon, Screen, Text, floatingBarBottom } from "@/ui";
import { useOlderIssuesSearch } from "./useWorkItems";
import { WorkItemGlyph } from "./WorkItemGlyph";

/**
 * Mobile `"Older issues"` search screen opened by `"Find older or cancelled"` at the end of Done (Doop `3SmQRHIdW6`).
 * Pre-search shows older Done (> 14 days) and cancelled issues, newest first; typing searches every issue.
 */
export function OlderIssuesScreen({ route, navigation }: RootScreenProps<"OlderIssues">) {
  const spaceId = route.params?.spaceId ?? null;
  const hostRoomId = route.params?.hostRoomId;
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const [query, setQuery] = useState("");
  const { rows, isLoading } = useOlderIssuesSearch(spaceId, query);
  const topInset = floatingBarBottom(insets.top, warm.circle) + 16;

  return (
    <Screen padded={false} underBars>
      <ScrollView
        testID="mobile-older-issues-screen"
        keyboardShouldPersistTaps="handled"
        style={{ flex: 1, backgroundColor: colors.background }}
        contentContainerStyle={{
          paddingTop: topInset,
          paddingBottom: insets.bottom + 24,
          paddingHorizontal: 18,
        }}
      >
        <View style={[styles.searchBox, { backgroundColor: colors.surfaceL3 }]}>
          <Icon name="search-outline" size={18} color={colors.textTertiary} />
          <TextInput
            testID="mobile-older-issues-search"
            value={query}
            onChangeText={setQuery}
            placeholder="Search issues"
            placeholderTextColor={colors.textTertiary}
            accessibilityLabel="Search issues"
            returnKeyType="search"
            autoCorrect={false}
            autoCapitalize="none"
            style={[styles.searchInput, { color: colors.text }]}
          />
          {query !== "" && (
            <Pressable accessibilityRole="button" accessibilityLabel="Clear search" onPress={() => setQuery("")} hitSlop={8}>
              <Icon name="close-circle" size={18} color={colors.textTertiary} />
            </Pressable>
          )}
        </View>

        {isLoading ? (
          <Text style={[styles.empty, { color: colors.textTertiary }]}>Searching…</Text>
        ) : rows.length === 0 ? (
          <Text style={[styles.empty, { color: colors.textTertiary }]}>
            {query.trim() ? "No matching issues" : "No older or cancelled issues"}
          </Text>
        ) : (
          <View testID="mobile-older-issues-results">
            {rows.map((row, idx) => (
              <Pressable
                key={row.threadId}
                testID={`mobile-older-issue-row-${row.threadId}`}
                accessibilityRole="button"
                accessibilityLabel={`${row.title}, ${row.subtitle}, ${row.key}`}
                onPress={() =>
                  navigation.navigate("IssueDetail", {
                    threadId: row.threadId,
                    key: row.key,
                    title: row.title,
                    spaceId,
                    hostRoomId,
                  })
                }
                style={({ pressed }) => [
                  styles.row,
                  idx > 0 && { borderTopWidth: 1, borderTopColor: colors.border },
                  pressed && styles.pressed,
                ]}
              >
                <View style={styles.glyphWrap}>
                  <WorkItemGlyph state={row.glyph} size={16} />
                </View>
                <View style={styles.rowBody}>
                  <Text style={[styles.rowTitle, { color: colors.text }]}>{row.title}</Text>
                  <Text style={[styles.rowSub, { color: colors.textSecondary }]}>{row.subtitle}</Text>
                </View>
                <Text style={[styles.rowKey, { color: colors.textTertiary }]}>{row.key}</Text>
              </Pressable>
            ))}
          </View>
        )}
      </ScrollView>

      <FloatingTopBar
        testID="older-issues-top-bar"
        left={<GlassCircle testID="older-issues-back" icon="chevron-back" label="Back" onPress={() => navigation.goBack()} />}
        center={
          <GlassPill style={{ height: warm.capsule, paddingHorizontal: 18, justifyContent: "center" }}>
            <Text style={[styles.headerTitle, { color: colors.text }]}>Older issues</Text>
          </GlassPill>
        }
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  pressed: { opacity: 0.7 },
  headerTitle: { fontSize: 16, fontWeight: "600", letterSpacing: -0.2 },
  searchBox: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    height: 44,
    borderRadius: 999,
    paddingHorizontal: 16,
    marginBottom: 10,
  },
  searchInput: {
    flex: 1,
    fontSize: 16,
    paddingVertical: 0,
  },
  empty: {
    fontSize: 14,
    lineHeight: 20,
    paddingVertical: 18,
  },
  row: {
    flexDirection: "row",
    alignItems: "flex-start",
    gap: 12,
    paddingVertical: 13,
    paddingHorizontal: 2,
  },
  glyphWrap: {
    marginTop: 2,
  },
  rowBody: {
    flex: 1,
    minWidth: 0,
  },
  rowTitle: {
    fontSize: 15,
    lineHeight: 20,
    fontWeight: "500",
  },
  rowSub: {
    fontSize: 13,
    lineHeight: 18,
    marginTop: 1,
  },
  rowKey: {
    fontSize: 12,
    fontWeight: "500",
    marginTop: 2,
  },
});
