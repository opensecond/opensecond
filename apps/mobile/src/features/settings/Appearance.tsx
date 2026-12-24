import { useNavigation } from "@react-navigation/native";
import type { NativeStackNavigationProp } from "@react-navigation/native-stack";
import { useQuery } from "@tanstack/react-query";
import * as Haptics from "expo-haptics";
import { useEffect, useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import type { ThemeChange, ThemeChatStyle, ThemePage } from "@/api";
import { agentLine } from "@/features/approvals/model";
import { splitAgentRooms } from "@/features/chat/rooms";
import { tintChange, tintChoices } from "@/features/ember/look";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootStackParamList } from "@/navigation/types";
import { prefsStore, themeStore } from "@/services";
import { connectionDiagnosis, offlineReason } from "@/state/connection";
import { useConnection, usePrefs, useThemeStore } from "@/state/hooks";
import type { AgentsPlace } from "@/state/prefs";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { currentTheme } from "@/state/theme";
import { fontFamilyFor, LIGHT_PREFERENCES, lightNames, minTap, resolveThemeOptions, useTheme, type LightPreference } from "@/theme";
import { Button, Face, Icon, type IconName, ListRow, Section, Segmented, Text, TextField, Toggle } from "@/ui";
import {
  APPEARANCE_OPTIONS,
  CHAT_STYLE_OPTIONS,
  CONTRAST_OPTIONS,
  DENSITY_OPTIONS,
  FONT_OPTIONS,
  RADIUS_OPTIONS,
  groupPresets,
} from "./appearanceModel";
import { contrastLines, normalHex } from "./contrast";
import { PresetCard } from "./PresetCard";

const agentsPlaces: readonly { value: AgentsPlace; label: string }[] = [
  { value: "below", label: "Below channels" },
  { value: "above", label: "Before paused channels" },
];

/**
 * Appearance Studio, kept on the server so every OpenSecond app signed in to it shares one look:
 * appearance mode, miniature theme preset cards (Modern & Classic), density, corner style,
 * typography, contrast, chat layout, custom accent, and ember tint.
 */
export function Appearance() {
  const { colors, radius, scheme, spacing, borderWidth } = useTheme();
  const cache = usePrefs((s) => s.themeCache);
  const local = usePrefs((s) => s.theme);
  const page = useMemo(() => currentTheme({ themeCache: cache, theme: local }), [cache, local]);
  const options = useMemo(() => resolveThemeOptions(page.choice), [page.choice]);
  const { quiet, modern, classic } = useMemo(() => groupPresets(page), [page]);
  const tints = useMemo(() => tintChoices(page), [page]);
  const held = usePrefs((s) => s.themePending !== null);
  // The warm look draws every reply in its own card bubble, so the chat layout choice has nothing to change there.
  const warmLook = usePrefs((s) => s.look) === "warm";
  const error = useThemeStore((s) => s.error);
  const saving = useThemeStore((s) => s.saving);
  const choose = themeStore.getState().choose;

  useEffect(() => inBackground(themeStore.getState().refresh(), "Appearance: refresh"), []);

  const pick = (change: ThemeChange) => {
    inBackground(Haptics.selectionAsync(), "Appearance: selectionAsync");
    inBackground(choose(change), "Appearance: choose");
  };

  const syncFooter = error
    ? `Not changed: ${error}`
    : held
      ? "Changed on this phone; syncs to OpenSecond when reachable."
      : saving
        ? "Syncing appearance across devices…"
        : "Synced across every OpenSecond device signed in to this server.";

  return (
    <View style={{ gap: spacing.lg }}>
      <WarmLook />
      <Section title="Appearance" footer={syncFooter}>
        <View key="mode" style={{ padding: spacing.md, gap: spacing.sm }}>
          <View
            accessibilityRole="radiogroup"
            accessibilityLabel="Appearance"
            style={[
              styles.modeTrack,
              {
                backgroundColor: colors.insetBg,
                borderWidth: 1,
                borderColor: colors.borderDefault,
                borderRadius: radius.md,
              },
            ]}
          >
            {APPEARANCE_OPTIONS.map((opt) => {
              const selected = page.choice.appearance === opt.value;
              return (
                <Pressable
                  key={opt.value}
                  testID={`appearance-mode-${opt.value}`}
                  onPress={() => pick({ appearance: opt.value })}
                  accessibilityRole="radio"
                  accessibilityState={{ selected }}
                  accessibilityLabel={opt.label}
                  style={[
                    styles.modeOption,
                    {
                      borderRadius: radius.sm,
                      paddingHorizontal: spacing.sm,
                      gap: spacing.xs + 2,
                      borderColor: selected ? colors.raisedEdge : "transparent",
                      backgroundColor: selected ? colors.raised : "transparent",
                    },
                  ]}
                >
                  <Icon
                    name={opt.icon}
                    size={16}
                    color={selected ? colors.accent : colors.textSecondary}
                    weight={selected ? "duotone" : "regular"}
                  />
                  <Text variant="callout" weight={selected ? "600" : "400"} tone={selected ? "primary" : "secondary"}>
                    {opt.label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
          <View style={[styles.row, { gap: spacing.xs }]}>
            <Icon
              name={error ? "warning-outline" : held ? "cloud-offline-outline" : "cloud-done-outline"}
              size={14}
              color={error ? colors.warning : held ? colors.textSecondary : colors.accent}
            />
            <Text variant="caption" tone={error ? "warning" : "secondary"}>
              {error ? "Sync error" : held ? "Pending sync" : saving ? "Saving…" : "Live preview & cloud sync"}
            </Text>
          </View>
        </View>
      </Section>

      <Section title="Theme">
        {quiet.length > 0 ? (
          <View key="quiet-presets" style={{ padding: spacing.md, gap: spacing.sm }}>
            <ControlLabel icon="contrast-outline" label="Quiet" accent />
            <View accessibilityRole="radiogroup" accessibilityLabel="Quiet themes" style={[styles.grid, { gap: spacing.sm }]}>
              {quiet.map((preset) => (
                <PresetCard key={preset.id} preset={preset} scheme={scheme} onPress={() => pick({ preset: preset.id, accent: null })} />
              ))}
            </View>
          </View>
        ) : null}
        {modern.length > 0 ? (
          <View key="modern-presets" style={{ padding: spacing.md, gap: spacing.sm }}>
            <ControlLabel icon="sparkles-outline" label="Modern" accent />
            <View accessibilityRole="radiogroup" accessibilityLabel="Modern themes" style={[styles.grid, { gap: spacing.sm }]}>
              {modern.map((preset) => (
                <PresetCard key={preset.id} preset={preset} scheme={scheme} onPress={() => pick({ preset: preset.id, accent: null })} />
              ))}
            </View>
          </View>
        ) : null}
        {classic.length > 0 ? (
          <View key="classic-presets" style={{ padding: spacing.md, gap: spacing.sm }}>
            <ControlLabel icon="color-palette-outline" label="Classic" />
            <View accessibilityRole="radiogroup" accessibilityLabel="Classic themes" style={[styles.grid, { gap: spacing.sm }]}>
              {classic.map((preset) => (
                <PresetCard key={preset.id} preset={preset} scheme={scheme} onPress={() => pick({ preset: preset.id, accent: null })} />
              ))}
            </View>
            {page.choice.accent !== null ? (
              <Text variant="footnote" tone="secondary">
                Custom accent {page.choice.accent} is active. Tap any preset above to restore its own accent.
              </Text>
            ) : null}
          </View>
        ) : null}
      </Section>

      <Section title="Layout & Typography">
        <View key="density" style={{ padding: spacing.md, gap: spacing.sm }}>
          <ControlLabel icon="layers-outline" label="Density" />
          <Segmented
            options={DENSITY_OPTIONS}
            value={options.density}
            onChange={(density) => pick({ density })}
            accessibilityLabel="Density"
          />
        </View>

        <View key="radius" style={{ padding: spacing.md, gap: spacing.sm }}>
          <ControlLabel icon="contract-outline" label="Corner style" />
          <Segmented
            options={RADIUS_OPTIONS}
            value={options.radius}
            onChange={(radiusChoice) => pick({ radius: radiusChoice })}
            accessibilityLabel="Corner style"
          />
        </View>

        <View key="font" style={{ padding: spacing.md, gap: spacing.sm }}>
          <ControlLabel icon="text-outline" label="Typography" />
          <View accessibilityRole="radiogroup" accessibilityLabel="Typography" style={[styles.grid, { gap: spacing.sm }]}>
            {FONT_OPTIONS.map((opt) => {
              const selected = options.font === opt.value;
              const family = fontFamilyFor(opt.value, Platform.OS);
              return (
                <Pressable
                  key={opt.value}
                  testID={`font-option-${opt.value}`}
                  onPress={() => pick({ font: opt.value })}
                  accessibilityRole="radio"
                  accessibilityState={{ selected }}
                  accessibilityLabel={opt.label}
                  style={({ pressed }) => [
                    styles.choiceTile,
                    {
                      borderRadius: radius.md,
                      borderColor: selected ? colors.accent : colors.outline,
                      borderWidth: selected ? 1.5 : borderWidth,
                      backgroundColor: selected ? colors.accentSoft : colors.surfaceRaised,
                      paddingHorizontal: spacing.md,
                      paddingVertical: spacing.sm,
                      gap: spacing.xs,
                      opacity: pressed ? 0.85 : 1,
                    },
                  ]}
                >
                  <View style={styles.tileTop}>
                    <Text
                      variant="headline"
                      weight="600"
                      style={[{ color: selected ? colors.accent : colors.text }, { fontFamily: family }]}
                    >
                      {opt.sample}
                    </Text>
                    {selected ? <Icon name="checkmark-circle" size={16} color={colors.accent} /> : null}
                  </View>
                  <Text
                    variant="caption"
                    weight={selected ? "600" : "400"}
                    tone={selected ? "primary" : "secondary"}
                    style={{ fontFamily: family }}
                  >
                    {opt.label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
        </View>

        <View key="contrast" style={{ padding: spacing.md, gap: spacing.sm }}>
          <ControlLabel icon="contrast-outline" label="Contrast" />
          <Segmented
            options={CONTRAST_OPTIONS}
            value={options.contrast}
            onChange={(contrast) => pick({ contrast })}
            accessibilityLabel="Contrast"
          />
          <Text variant="caption" tone="secondary">
            Boosts dividers, card borders, and secondary text contrast.
          </Text>
        </View>

        {warmLook ? null : (
          <View key="chat-style" style={{ padding: spacing.md, gap: spacing.sm }}>
            <ControlLabel icon="chatbubble-ellipses-outline" label="Chat layout" />
            <View accessibilityRole="radiogroup" accessibilityLabel="Chat layout" style={[styles.row, { gap: spacing.sm }]}>
              {CHAT_STYLE_OPTIONS.map((opt) => {
                const selected = options.chatStyle === opt.value;
                return (
                  <Pressable
                    key={opt.value}
                    testID={`chat-style-${opt.value}`}
                    onPress={() => pick({ chatStyle: opt.value })}
                    accessibilityRole="radio"
                    accessibilityState={{ selected }}
                    accessibilityLabel={opt.label}
                    style={({ pressed }) => [
                      styles.chatOption,
                      {
                        borderRadius: radius.md,
                        borderColor: selected ? colors.accent : colors.outline,
                        borderWidth: selected ? 1.5 : borderWidth,
                        backgroundColor: selected ? colors.accentSoft : colors.surfaceRaised,
                        padding: spacing.sm,
                        gap: spacing.xs + 2,
                        opacity: pressed ? 0.85 : 1,
                      },
                    ]}
                  >
                    <ChatLayoutPreview kind={opt.value} selected={selected} />
                    <View style={styles.tileTop}>
                      <View style={styles.fill}>
                        <Text variant="callout" weight="600" style={selected ? { color: colors.accent } : undefined}>
                          {opt.label}
                        </Text>
                        <Text variant="caption" tone="secondary" numberOfLines={1}>
                          {opt.subtitle}
                        </Text>
                      </View>
                      {selected ? <Icon name="checkmark-circle" size={16} color={colors.accent} /> : null}
                    </View>
                  </Pressable>
                );
              })}
            </View>
          </View>
        )}
      </Section>

      <Section title="Custom Accent">
        {/* A new saved colour (here or from another device) starts the field again. */}
        <CustomAccent key={`custom:${page.choice.accent ?? ""}`} page={page} />
      </Section>

      {tints.length > 0 ? (
        <Section title="Assistant Tint" footer="The glowing face tint shown across your assistant's mark.">
          <View key="tints" style={{ padding: spacing.md, gap: spacing.sm }}>
            <ControlLabel icon="flame-outline" label="Face tint" accent />
            <View accessibilityRole="radiogroup" accessibilityLabel="Assistant tint" style={[styles.row, styles.wrap, { gap: spacing.sm }]}>
              {tints.map((tint) => (
                <Pressable
                  key={tint.id}
                  testID={`ember-tint-${tint.id}`}
                  onPress={() => pick(tintChange(tint.id))}
                  accessibilityRole="radio"
                  accessibilityState={{ selected: tint.selected }}
                  accessibilityLabel={tint.isDefault ? `${tint.name} ember, default` : `${tint.name} ember`}
                  style={({ pressed }) => [styles.tint, { gap: spacing.xs, opacity: pressed ? 0.75 : 1 }]}
                >
                  <View style={[styles.tintRing, { borderColor: tint.selected ? colors.accent : "transparent" }]}>
                    <Face size={36} tint={tint.id} />
                  </View>
                  <Text variant="caption" weight={tint.selected ? "600" : "400"} tone={tint.selected ? "primary" : "secondary"}>
                    {tint.name}
                  </Text>
                </Pressable>
              ))}
            </View>
          </View>
        </Section>
      ) : null}
    </View>
  );
}

function ControlLabel({ icon, label, accent = false }: { icon: IconName; label: string; accent?: boolean }) {
  const { colors, spacing } = useTheme();
  return (
    <View style={[styles.row, { gap: spacing.xs + 2 }]}>
      <Icon name={icon} size={16} weight="duotone" color={accent ? colors.accent : colors.textSecondary} />
      <Text variant="callout" weight="600">
        {label}
      </Text>
    </View>
  );
}

function ChatLayoutPreview({ kind, selected }: { kind: ThemeChatStyle; selected: boolean }) {
  const { colors, radius } = useTheme();
  const isBubbles = kind === "bubbles";
  return (
    <View
      style={[
        styles.chatPreview,
        {
          backgroundColor: colors.background,
          borderColor: selected ? colors.accent : colors.border,
          borderRadius: Math.max(4, radius.sm),
        },
      ]}
    >
      <View style={[styles.chatMine, { backgroundColor: colors.bubbleMine }]} />
      {isBubbles ? (
        <View
          style={[
            styles.chatBubbleTheirs,
            {
              backgroundColor: colors.bubbleTheirs,
              borderColor: colors.bubbleTheirsEdge,
              borderRadius: Math.max(4, radius.sm),
            },
          ]}
        >
          <View style={[styles.chatLine, { backgroundColor: colors.text, width: "86%" }]} />
          <View style={[styles.chatLine, { backgroundColor: colors.textSecondary, width: "60%" }]} />
        </View>
      ) : (
        <View style={styles.chatOpenTheirs}>
          <View style={[styles.chatLine, { backgroundColor: colors.text, width: "92%" }]} />
          <View style={[styles.chatLine, { backgroundColor: colors.textSecondary, width: "68%" }]} />
        </View>
      )}
    </View>
  );
}

/**
 * The rooms list, as this phone shows it: whether the agents' rooms show, and whether they sit after the paused fold or
 * before it. While hidden, each agent is listed here instead and opens its room, so hiding one loses nothing.
 */
export function RoomsList() {
  const { spacing } = useTheme();
  const showAgents = usePrefs((s) => s.showAgents);
  const agentsPlace = usePrefs((s) => s.agentsPlace);
  const state = useOpenSecondState();
  const navigation = useNavigation<NativeStackNavigationProp<RootStackParamList>>();
  const agents = useMemo(
    () => splitAgentRooms(state.data?.rooms ?? [], state.data?.agents).agents,
    [state.data?.rooms, state.data?.agents],
  );
  const prefs = prefsStore.getState();
  // As the rooms list opens a room: it becomes the one on screen, in Chat.
  const open = (id: number) => {
    inBackground(Haptics.selectionAsync(), "RoomsList: selectionAsync");
    prefsStore.getState().setRoom(id);
    openChat(navigation, { room: id });
  };
  const listed = !showAgents && agents.length > 0;
  return (
    <Section title="Channels list" footer={listed ? "Hidden agents stay here; tap one to open its channel." : undefined}>
      <ListRow
        key="show"
        icon="people-circle-outline"
        title="Show agents"
        trailing={<Toggle value={showAgents} onChange={prefs.setShowAgents} label="Show agents" />}
      />
      <View key="place" style={{ gap: spacing.sm, padding: spacing.md }}>
        <Text variant="callout" weight="600" tone={showAgents ? "primary" : "tertiary"}>
          Where agents sit
        </Text>
        <Segmented
          options={agentsPlaces}
          value={agentsPlace}
          onChange={prefs.setAgentsPlace}
          disabled={!showAgents}
          accessibilityLabel="Where agents sit"
        />
      </View>
      {listed
        ? agents.map(({ room, agent }) => (
            <ListRow
              key={`agent:${room.id}`}
              icon="person-circle-outline"
              title={room.name}
              subtitle={agentLine(agent)}
              onPress={() => open(room.id)}
            />
          ))
        : null}
    </Section>
  );
}

/** How a session's screen reads: calm (the agent's words, its work folded), or every step with its details. */
export function SessionsLook() {
  const sessionDetails = usePrefs((s) => s.sessionDetails);
  const sessionThinking = usePrefs((s) => s.sessionThinking);
  const prefs = prefsStore.getState();
  return (
    <Section
      title="Sessions"
      footer="Calm shows the agent's words and folds its tool work into a line per group. Details also show its commands, timers and tokens."
    >
      <ListRow
        key="details"
        icon="code-slash-outline"
        title="Show technical details"
        trailing={<Toggle value={sessionDetails} onChange={prefs.setSessionDetails} label="Show technical details" />}
      />
      <ListRow
        key="thinking"
        icon="bulb-outline"
        title="Show thinking"
        trailing={<Toggle value={sessionThinking} onChange={prefs.setSessionThinking} label="Show thinking" />}
      />
    </Section>
  );
}

// A hex of your own, previewed by the server as you type (its contrast, and what it had to change), saved on Apply.
function CustomAccent({ page }: { page: ThemePage }) {
  const { colors, radius, spacing, scheme } = useTheme();
  const noInternet = useConnection((s) => connectionDiagnosis(s) === "offline_no_internet");
  const offline = useConnection(offlineReason);
  const [applying, setApplying] = useState(false);
  const saved = page.choice.accent;
  const [draft, setDraft] = useState(saved ?? "");
  const typed = useDebounced(draft.trim(), 400);
  const hex = normalHex(typed);
  const preview = useQuery({
    queryKey: queryKeys.themePreview(hex ?? ""),
    queryFn: ({ signal }) => themeStore.getState().preview(hex!, signal),
    enabled: hex !== null && !offline,
    staleTime: Infinity,
    retry: false,
  });
  const shown = hex !== null ? preview.data : undefined;
  const tokens = shown?.tokens[scheme];
  const apply = () => {
    if (!hex || !shown) return;
    setApplying(true);
    inBackground(
      themeStore
        .getState()
        .choose({ accent: hex }, shown)
        .finally(() => setApplying(false)),
      "Appearance: choose",
    );
  };
  const clear = () => {
    setDraft("");
    if (saved !== null) inBackground(themeStore.getState().choose({ accent: null }), "Appearance: choose");
  };

  const note = noInternet
    ? "A custom colour needs an internet connection."
    : offline
      ? "A custom colour needs OpenSecond's server, which can't be reached now."
      : typed !== "" && hex === null
        ? "A hex colour like #3366FF or #36F."
        : preview.error
          ? `No preview: ${preview.error.message}`
          : null;
  return (
    <View style={{ gap: spacing.sm, padding: spacing.md }}>
      <ControlLabel icon="eyedrop-outline" label="Custom colour" />
      <View style={[styles.row, { gap: spacing.sm }]}>
        <TextField
          value={draft}
          onChangeText={setDraft}
          placeholder="#3366FF"
          autoCapitalize="characters"
          autoCorrect={false}
          maxLength={7}
          accessibilityLabel="Custom colour, a hex code"
          style={styles.fill}
        />
        {tokens ? (
          <View
            accessibilityLabel={`Preview: ${tokens.accent}`}
            style={[styles.sample, { backgroundColor: tokens.accent, borderRadius: radius.md, paddingHorizontal: spacing.md }]}
          >
            <Text weight="600" style={{ color: tokens.onAccent }}>
              Aa
            </Text>
          </View>
        ) : null}
      </View>
      {note ? (
        <Text variant="footnote" tone={offline ? "secondary" : "warning"}>
          {note}
        </Text>
      ) : shown ? (
        contrastLines(shown, scheme).map((line) => (
          <Text key={line} variant="footnote" tone="secondary">
            {line}
          </Text>
        ))
      ) : null}
      <View style={[styles.row, { gap: spacing.sm }]}>
        <Button label="Apply" onPress={apply} disabled={!shown || offline !== null || hex === saved} loading={applying} />
        {saved !== null || draft !== "" ? <Button label="Clear" variant="plain" onPress={clear} /> : null}
      </View>
      {saved !== null ? (
        <View style={[styles.row, { gap: spacing.xs }]}>
          <Icon name="color-palette-outline" size={14} color={colors.textSecondary} />
          <Text variant="caption" tone="secondary">
            Clear goes back to the preset&apos;s own colour.
          </Text>
        </View>
      ) : null}
    </View>
  );
}

function useDebounced(value: string, ms: number): string {
  const [shown, setShown] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setShown(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return shown;
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  wrap: { flexWrap: "wrap" },
  fill: { flex: 1 },
  grid: { flexDirection: "row", flexWrap: "wrap" },
  modeTrack: { flexDirection: "row", padding: 3, gap: 3 },
  modeOption: {
    flex: 1,
    minHeight: minTap - 6,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    borderWidth: 1,
  },
  choiceTile: {
    flexBasis: "47%",
    flexGrow: 1,
    maxWidth: "50%",
    minHeight: minTap,
    justifyContent: "center",
  },
  tileTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  chatOption: { flex: 1 },
  chatPreview: {
    height: 44,
    borderWidth: 1,
    padding: 6,
    gap: 5,
    justifyContent: "center",
  },
  chatMine: {
    alignSelf: "flex-end",
    width: "42%",
    height: 6,
    borderRadius: 999,
  },
  chatBubbleTheirs: {
    alignSelf: "flex-start",
    width: "76%",
    borderWidth: StyleSheet.hairlineWidth,
    padding: 4,
    gap: 3,
  },
  chatOpenTheirs: {
    alignSelf: "stretch",
    gap: 3,
  },
  chatLine: {
    height: 3,
    borderRadius: 1.5,
  },
  tint: { minWidth: minTap, minHeight: minTap, alignItems: "center", justifyContent: "center" },
  tintRing: { borderRadius: 999, borderWidth: 2, padding: 2 },
  sample: { height: minTap, alignItems: "center", justifyContent: "center" },
});

/**
 * The warm look, kept on this phone: on (the default), Morning or Evening, or the phone's own light; off, the theme
 * OpenSecond keeps for every device below.
 */
export function WarmLook() {
  const { spacing } = useTheme();
  const look = usePrefs((s) => s.look);
  const light = usePrefs((s) => s.light);
  const warm = look === "warm";
  return (
    <Section
      title="Look"
      footer={warm ? "Morning and Evening, on this phone. The sun colour only ever means yes, or that something waits on you." : undefined}
    >
      <ListRow
        title="Warm look"
        subtitle={warm ? "Morning light and Evening charcoal" : "The theme below, from OpenSecond"}
        trailing={<Toggle value={warm} label="Warm look" onChange={(on) => prefsStore.getState().setLook(on ? "warm" : "classic")} />}
      />
      {warm ? (
        <View testID="warm-light" style={{ padding: spacing.md }}>
          <Segmented<LightPreference>
            accessibilityLabel="Light"
            value={light}
            options={LIGHT_PREFERENCES.map((value) => ({ value, label: lightNames[value] }))}
            onChange={(value) => {
              inBackground(Haptics.selectionAsync(), "Appearance: light");
              prefsStore.getState().setLight(value);
            }}
          />
        </View>
      ) : null}
    </Section>
  );
}
