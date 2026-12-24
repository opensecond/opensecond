import * as Haptics from "expo-haptics";
import { useCallback, useLayoutEffect, useMemo, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { KnownNotificationMode, KnownNotificationPreview, KnownNotificationPriority, KnownNotificationSound } from "@/api";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { useRoomNotificationsStore } from "@/state/hooks";
import { useOpenSecondState, usePatchRoomNotifications, useRoomNotifications } from "@/state/queries";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { minTap, useTheme } from "@/theme";
import { Button, Icon, Loading, PickChip, Screen, Section, Segmented, Text, TextField, usePullRefresh } from "@/ui";
import {
  BADGE_COLOR_PRESETS,
  BADGE_GLYPH_PRESETS,
  DEFAULT_ROOM_NOTIFICATION_PREFS,
  MAX_CUSTOM_TITLE_CHARS,
  MODE_OPTIONS,
  MUTE_DURATION_PRESETS,
  PREVIEW_OPTIONS,
  PRIORITY_OPTIONS,
  SOUND_OPTIONS,
  buildRoomNotificationPatch,
  computeMutedUntil,
  effectiveNotificationMode,
  formatMuteRemaining,
  isDefaultRoomNotificationPrefs,
  normalizeRoomNotificationPrefs,
  validateBadgeColor,
  validateBadgeGlyph,
  validateCustomTitle,
  validateImageIconPath,
  type MutePresetId,
  type NormalizedRoomNotificationPrefs,
} from "./model";
import { NotificationBannerPreview } from "./NotificationBannerPreview";
import { RoomGeometryMark } from "./RoomGeometryMark";
import {
  roomGeometryLabel,
  ROOM_GEOMETRY_SHAPES,
  defaultRoomGeometry,
  defaultRoomGeometryColor,
  parseRoomGeometryShape,
  ROOM_ICON_PALETTE,
  roomGeometryColor,
  roomIconColorId,
  roomIconShade,
  type RoomGeometryShape,
} from "./roomGeometries";

type IconKindChoice = "geometry" | "none" | "badge" | "image";

interface NotificationDraft {
  mode: KnownNotificationMode;
  mutedUntil: number | null;
  priority: KnownNotificationPriority;
  sound: KnownNotificationSound;
  preview: KnownNotificationPreview;
  customTitleText: string;
  iconKind: IconKindChoice;
  badgeGlyph: string;
  badgeColor: string;
  imagePath: string;
  geometryShape: RoomGeometryShape;
  /** `null` draws in the theme's monochrome ink. */
  geometryColor: string | null;
  mutePreset: MutePresetId | null;
}

const ICON_KIND_OPTIONS: readonly { value: IconKindChoice; label: string }[] = [
  { value: "geometry", label: "Geometry" },
  { value: "none", label: "Default" },
  { value: "badge", label: "Badge" },
  { value: "image", label: "Image" },
];

/** The editable draft for `prefs`; `roomKey` (the room id) picks the geometry a room shows by default. */
export function draftFromPrefs(prefs: NormalizedRoomNotificationPrefs, roomKey = ""): NotificationDraft {
  const iconKind: IconKindChoice = prefs.icon?.kind ?? "none";
  const geometry = prefs.icon?.kind === "geometry" ? prefs.icon : null;
  return {
    mode: prefs.mode,
    mutedUntil: prefs.mutedUntil,
    priority: prefs.priority,
    sound: prefs.sound,
    preview: prefs.preview,
    customTitleText: prefs.customTitle ?? "",
    iconKind,
    badgeGlyph: prefs.icon?.kind === "badge" ? prefs.icon.glyph : "🔥",
    badgeColor: prefs.icon?.kind === "badge" ? prefs.icon.color : BADGE_COLOR_PRESETS[0]!,
    imagePath: prefs.icon?.kind === "image" ? prefs.icon.path : "",
    geometryShape: (geometry && parseRoomGeometryShape(geometry.shape)) ?? defaultRoomGeometry(roomKey),
    geometryColor: geometry?.color ?? null,
    mutePreset: prefs.mode === "muted" && prefs.mutedUntil === null ? "forever" : null,
  };
}

export function resolveDraftPrefs(draft: NotificationDraft): {
  prefs: NormalizedRoomNotificationPrefs;
  titleError: string | null;
  glyphError: string | null;
  colorError: string | null;
  imageError: string | null;
} {
  const titleCheck = validateCustomTitle(draft.customTitleText);
  const titleError = titleCheck.ok ? null : titleCheck.error;

  let glyphError: string | null = null;
  let colorError: string | null = null;
  let imageError: string | null = null;
  let icon: NormalizedRoomNotificationPrefs["icon"] = null;

  if (draft.iconKind === "badge") {
    const glyphCheck = validateBadgeGlyph(draft.badgeGlyph);
    const colorCheck = validateBadgeColor(draft.badgeColor);
    if (!glyphCheck.ok) glyphError = glyphCheck.error;
    if (!colorCheck.ok) colorError = colorCheck.error;
    if (glyphCheck.ok && colorCheck.ok) {
      icon = { kind: "badge", glyph: glyphCheck.value, color: colorCheck.value };
    }
  } else if (draft.iconKind === "image") {
    const imageCheck = validateImageIconPath(draft.imagePath);
    if (!imageCheck.ok) imageError = imageCheck.error;
    else icon = { kind: "image", path: imageCheck.value };
  } else if (draft.iconKind === "geometry") {
    const tint = draft.geometryColor ? validateBadgeColor(draft.geometryColor) : null;
    icon = tint?.ok
      ? { kind: "geometry", shape: draft.geometryShape, color: tint.value }
      : { kind: "geometry", shape: draft.geometryShape };
  }

  return {
    prefs: {
      mode: draft.mode,
      mutedUntil: draft.mode === "muted" ? draft.mutedUntil : null,
      priority: draft.priority,
      sound: draft.sound,
      preview: draft.preview,
      customTitle: titleCheck.ok ? titleCheck.value : null,
      icon,
    },
    titleError,
    glyphError,
    colorError,
    imageError,
  };
}

/** Per-room notification rules, mute timer presets, sound, preview privacy, custom title, and custom room icon. */
export function RoomNotificationsScreen({ route, navigation }: RootScreenProps<"RoomNotifications">) {
  const { room, roomName: paramRoomName } = route.params;
  const { colors, radius, spacing, scheme } = useTheme();

  const stateQuery = useOpenSecondState(room);
  const prefsQuery = useRoomNotifications(room);
  const patchMutation = usePatchRoomNotifications(room);
  const storePrefs = useRoomNotificationsStore((s) => selectRoomNotificationPrefs(s, room));

  const stateRoom = stateQuery.data?.rooms?.find((entry) => entry.id === room);
  const roomName = paramRoomName ?? stateRoom?.name ?? `Room ${room}`;

  const serverPrefs = useMemo(() => {
    if (prefsQuery.data) return normalizeRoomNotificationPrefs(prefsQuery.data.notifications);
    if (stateQuery.data?.room === room && stateQuery.data.roomNotifications) {
      return normalizeRoomNotificationPrefs(stateQuery.data.roomNotifications);
    }
    if (stateRoom?.notifications) return normalizeRoomNotificationPrefs(stateRoom.notifications);
    return storePrefs;
  }, [prefsQuery.data, room, stateQuery.data, stateRoom, storePrefs]);

  // `localDraft` stays null until the user edits, so live SSE updates from other devices apply immediately.
  const [localDraft, setLocalDraft] = useState<NotificationDraft | null>(null);
  const roomKey = String(room);
  const autoColor = defaultRoomGeometryColor(roomKey);
  const draft = useMemo(() => localDraft ?? draftFromPrefs(serverPrefs, roomKey), [localDraft, roomKey, serverPrefs]);
  const pickedColorId = roomIconColorId(draft.geometryColor);
  const geometryColorLabel =
    draft.geometryColor === null
      ? `Auto (${ROOM_ICON_PALETTE.find((c) => c.id === autoColor)!.label})`
      : (ROOM_ICON_PALETTE.find((c) => c.id === pickedColorId)?.label ?? "Custom");

  const updateDraft = useCallback(
    (updater: (prev: NotificationDraft) => NotificationDraft) => {
      setLocalDraft((prev) => updater(prev ?? draftFromPrefs(serverPrefs, roomKey)));
    },
    [roomKey, serverPrefs],
  );

  const resolved = useMemo(() => resolveDraftPrefs(draft), [draft]);
  const hasValidationError = Boolean(resolved.titleError || resolved.glyphError || resolved.colorError || resolved.imageError);
  const pendingPatch = useMemo(
    () => (hasValidationError ? null : buildRoomNotificationPatch(serverPrefs, resolved.prefs)),
    [hasValidationError, resolved.prefs, serverPrefs],
  );
  const dirty = pendingPatch !== null;
  const canSave = dirty && !hasValidationError && !patchMutation.isPending;

  const commitPatch = useCallback(
    (patch: NonNullable<ReturnType<typeof buildRoomNotificationPatch>>) => {
      patchMutation.mutate(patch, {
        onSuccess: () => {
          setLocalDraft(null);
          inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "RoomNotifications: haptic");
        },
      });
    },
    [patchMutation],
  );

  const handleSave = useCallback(() => {
    if (!pendingPatch || hasValidationError || patchMutation.isPending) return;
    commitPatch(pendingPatch);
  }, [commitPatch, hasValidationError, patchMutation.isPending, pendingPatch]);

  const handleReset = useCallback(() => {
    const patch = buildRoomNotificationPatch(serverPrefs, DEFAULT_ROOM_NOTIFICATION_PREFS);
    if (!patch) {
      setLocalDraft(null);
      return;
    }
    commitPatch(patch);
  }, [commitPatch, serverPrefs]);

  const handleUnmuteNow = useCallback(() => {
    updateDraft((prev) => ({ ...prev, mode: "all", mutedUntil: null, mutePreset: null }));
    if (effectiveNotificationMode(serverPrefs) === "muted" || serverPrefs.mode === "muted") {
      commitPatch({ mode: "all", mutedUntil: null });
    }
  }, [commitPatch, serverPrefs, updateDraft]);

  useLayoutEffect(() => {
    navigation.setOptions({
      title: `${roomName} notifications`,
      headerRight: () => (
        <Pressable
          onPress={handleSave}
          disabled={!canSave}
          accessibilityRole="button"
          accessibilityLabel="Save channel notification settings"
          accessibilityState={{ disabled: !canSave }}
          hitSlop={12}
        >
          <Text weight="600" style={{ color: canSave ? colors.accent : colors.textTertiary }}>
            {patchMutation.isPending ? "Saving…" : "Save"}
          </Text>
        </Pressable>
      ),
    });
  }, [canSave, colors.accent, colors.textTertiary, handleSave, navigation, patchMutation.isPending, roomName]);

  const pull = usePullRefresh(async () => {
    await Promise.all([prefsQuery.refetch(), stateQuery.refetch()]);
  });

  if (prefsQuery.isPending && stateQuery.isPending) {
    return <Loading label="Loading notification settings" />;
  }

  const modeOption = MODE_OPTIONS.find((item) => item.value === draft.mode);
  const priorityOption = PRIORITY_OPTIONS.find((item) => item.value === draft.priority);
  const previewOption = PREVIEW_OPTIONS.find((item) => item.value === draft.preview);
  const muteRemaining = draft.mode === "muted" ? formatMuteRemaining(draft.mutedUntil) : null;
  const isDefaultServer = isDefaultRoomNotificationPrefs(serverPrefs);
  const canReset = !isDefaultServer || !isDefaultRoomNotificationPrefs(resolved.prefs);

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg, paddingBottom: spacing.xl }}>
        <Section title="Preview" subtitle="Updates live as you adjust title, preview privacy, urgency, sound, and icon.">
          <View key="preview" style={{ padding: spacing.md }}>
            <NotificationBannerPreview roomName={roomName} roomKey={roomKey} prefs={resolved.prefs} />
          </View>
        </Section>

        {patchMutation.isError ? (
          <View style={[styles.errorBanner, { backgroundColor: colors.surfaceRaised, borderColor: colors.danger, padding: spacing.md }]}>
            <Text variant="footnote" tone="danger">
              Couldn’t save changes: {patchMutation.error.message}
            </Text>
          </View>
        ) : null}

        <Section title="Delivery mode" footer={modeOption?.description}>
          <View key="mode" style={{ padding: spacing.md, gap: spacing.md }}>
            <Segmented
              options={MODE_OPTIONS.map((o) => ({ value: o.value, label: o.shortLabel }))}
              value={draft.mode}
              onChange={(mode) =>
                updateDraft((prev) => ({
                  ...prev,
                  mode,
                  mutedUntil: mode === "muted" ? prev.mutedUntil : null,
                  mutePreset: mode === "muted" ? (prev.mutedUntil === null ? "forever" : prev.mutePreset) : null,
                }))
              }
              accessibilityLabel="Delivery mode"
            />
            {draft.mode === "muted" ? (
              <View style={{ gap: spacing.sm }}>
                <Text variant="footnote" tone="secondary" weight="600">
                  Mute duration
                </Text>
                <View style={[styles.chipWrap, { gap: spacing.sm }]}>
                  {MUTE_DURATION_PRESETS.map((preset) => {
                    const selected =
                      draft.mutePreset !== null ? draft.mutePreset === preset.id : preset.id === "forever" && draft.mutedUntil === null;
                    return (
                      <PickChip
                        key={preset.id}
                        label={preset.label}
                        selected={selected}
                        check
                        accessibilityLabel={`Mute for ${preset.label}`}
                        onPress={() =>
                          updateDraft((prev) => ({
                            ...prev,
                            mode: "muted",
                            mutedUntil: computeMutedUntil(preset.id),
                            mutePreset: preset.id,
                          }))
                        }
                      />
                    );
                  })}
                </View>
                <View style={styles.muteStatusRow}>
                  <Text variant="footnote" tone="secondary" style={styles.fill}>
                    {draft.mutedUntil === null
                      ? "Muted until you unmute this channel."
                      : muteRemaining
                        ? `Mute active · ${muteRemaining}`
                        : "Previous mute window expired — choose a duration or switch mode."}
                  </Text>
                  {effectiveNotificationMode(serverPrefs) === "muted" || serverPrefs.mode === "muted" ? (
                    <Button label="Unmute now" variant="plain" onPress={handleUnmuteNow} disabled={patchMutation.isPending} />
                  ) : null}
                </View>
              </View>
            ) : null}
          </View>
        </Section>

        <Section title="Urgency" footer={priorityOption?.description}>
          <View key="priority" style={{ padding: spacing.md }}>
            <Segmented
              options={PRIORITY_OPTIONS.map((o) => ({ value: o.value, label: o.shortLabel }))}
              value={draft.priority}
              onChange={(priority) => updateDraft((prev) => ({ ...prev, priority }))}
              accessibilityLabel="Notification urgency"
            />
          </View>
        </Section>

        <Section title="Sound" subtitle="Select an alert tone for notifications from this channel.">
          <View key="sound" style={[styles.chipWrap, { padding: spacing.md, gap: spacing.sm }]}>
            {SOUND_OPTIONS.map((option) => (
              <PickChip
                key={option.value}
                label={option.label}
                selected={draft.sound === option.value}
                check
                icon={option.value === "silent" ? "volume-mute-outline" : "musical-note-outline"}
                accessibilityLabel={`Sound ${option.label}`}
                onPress={() => updateDraft((prev) => ({ ...prev, sound: option.value }))}
              />
            ))}
          </View>
        </Section>

        <Section title="Lock-screen preview & title" footer={previewOption?.description}>
          <View key="preview-controls" style={{ padding: spacing.md, gap: spacing.md }}>
            <Segmented
              options={PREVIEW_OPTIONS.map((o) => ({ value: o.value, label: o.shortLabel }))}
              value={draft.preview}
              onChange={(preview) => updateDraft((prev) => ({ ...prev, preview }))}
              accessibilityLabel="Notification preview visibility"
            />
            <View style={{ gap: spacing.xs }}>
              <View style={styles.fieldHeader}>
                <Text variant="footnote" weight="600" tone="secondary">
                  Custom notification title
                </Text>
                {draft.customTitleText.trim() !== "" ? (
                  <Pressable
                    onPress={() => updateDraft((prev) => ({ ...prev, customTitleText: "" }))}
                    accessibilityRole="button"
                    accessibilityLabel="Clear custom title"
                    hitSlop={8}
                  >
                    <Text variant="footnote" tone="accent">
                      Clear
                    </Text>
                  </Pressable>
                ) : null}
              </View>
              <TextField
                value={draft.customTitleText}
                onChangeText={(customTitleText) => updateDraft((prev) => ({ ...prev, customTitleText }))}
                placeholder={roomName}
                maxLength={MAX_CUSTOM_TITLE_CHARS}
                accessibilityLabel="Custom notification title"
                returnKeyType="done"
              />
              {resolved.titleError ? (
                <Text variant="caption" tone="danger">
                  {resolved.titleError}
                </Text>
              ) : (
                <Text variant="caption" tone="tertiary">
                  Overrides “{roomName}” in push banners (ignored when preview is Hidden).
                </Text>
              )}
            </View>
          </View>
        </Section>

        <Section title="Channel icon" subtitle="Shown on iOS Communication Notifications, Android alerts, and channel lists.">
          <View key="icon-controls" style={{ padding: spacing.md, gap: spacing.md }}>
            <Segmented
              options={ICON_KIND_OPTIONS}
              value={draft.iconKind}
              onChange={(iconKind) => updateDraft((prev) => ({ ...prev, iconKind }))}
              accessibilityLabel="Channel icon style"
            />
            {draft.iconKind === "geometry" ? (
              <View style={{ gap: spacing.md }}>
                <View style={styles.geometryGrid}>
                  {ROOM_GEOMETRY_SHAPES.map((shape) => {
                    const selected = draft.geometryShape === shape;
                    return (
                      <View key={shape} style={styles.geometryCell}>
                        <Pressable
                          onPress={() => updateDraft((prev) => ({ ...prev, geometryShape: shape }))}
                          accessibilityRole="button"
                          accessibilityLabel={roomGeometryLabel(shape)}
                          accessibilityState={{ selected }}
                          style={({ pressed }) => [
                            styles.geometryTile,
                            {
                              borderRadius: radius.md,
                              borderColor: selected ? colors.focal : colors.border,
                              backgroundColor: selected ? colors.focalSoft : pressed ? colors.surfaceRaised : "transparent",
                            },
                          ]}
                        >
                          <RoomGeometryMark shape={shape} size={26} color={roomGeometryColor(draft.geometryColor, roomKey, scheme)} />
                        </Pressable>
                      </View>
                    );
                  })}
                </View>
                <View style={{ gap: spacing.xs }}>
                  <Text variant="footnote" weight="600" tone="secondary">
                    {roomGeometryLabel(draft.geometryShape)} · {geometryColorLabel}
                  </Text>
                  <View style={[styles.chipWrap, { gap: spacing.sm }]}>
                    <Pressable
                      onPress={() => updateDraft((prev) => ({ ...prev, geometryColor: null }))}
                      accessibilityRole="button"
                      accessibilityLabel="Automatic colour"
                      accessibilityState={{ selected: draft.geometryColor === null }}
                      style={[styles.swatchOuter, { borderColor: draft.geometryColor === null ? colors.focal : "transparent" }]}
                    >
                      <View style={[styles.swatchInner, styles.autoSwatch, { backgroundColor: roomIconShade(autoColor, scheme) }]}>
                        <Text variant="caption" weight="600" style={{ color: colors.onFocal }}>
                          A
                        </Text>
                      </View>
                    </Pressable>
                    {ROOM_ICON_PALETTE.map((hue) => {
                      const selected = pickedColorId === hue.id;
                      return (
                        <Pressable
                          key={hue.id}
                          onPress={() => updateDraft((prev) => ({ ...prev, geometryColor: hue.deep }))}
                          accessibilityRole="button"
                          accessibilityLabel={`${hue.label} colour`}
                          accessibilityState={{ selected }}
                          style={[styles.swatchOuter, { borderColor: selected ? colors.focal : "transparent" }]}
                        >
                          <View style={[styles.swatchInner, { backgroundColor: roomIconShade(hue.id, scheme) }]} />
                        </Pressable>
                      );
                    })}
                  </View>
                </View>
              </View>
            ) : null}

            {draft.iconKind === "badge" ? (
              <View style={{ gap: spacing.md }}>
                <View style={{ gap: spacing.xs }}>
                  <Text variant="footnote" weight="600" tone="secondary">
                    Emoji or short glyph
                  </Text>
                  <View style={[styles.chipWrap, { gap: spacing.sm }]}>
                    {BADGE_GLYPH_PRESETS.map((glyph) => {
                      const selected = draft.badgeGlyph.trim() === glyph;
                      return (
                        <Pressable
                          key={glyph}
                          onPress={() => updateDraft((prev) => ({ ...prev, badgeGlyph: glyph }))}
                          accessibilityRole="button"
                          accessibilityLabel={`Select glyph ${glyph}`}
                          accessibilityState={{ selected }}
                          style={[
                            styles.glyphChip,
                            {
                              borderColor: selected ? colors.accent : colors.border,
                              backgroundColor: selected ? `${colors.accent}1A` : colors.surfaceRaised,
                            },
                          ]}
                        >
                          <Text style={styles.glyphText}>{glyph}</Text>
                        </Pressable>
                      );
                    })}
                  </View>
                  <TextField
                    value={draft.badgeGlyph}
                    onChangeText={(badgeGlyph) => updateDraft((prev) => ({ ...prev, badgeGlyph }))}
                    placeholder="🔥"
                    maxLength={8}
                    accessibilityLabel="Custom badge glyph"
                  />
                  {resolved.glyphError ? (
                    <Text variant="caption" tone="danger">
                      {resolved.glyphError}
                    </Text>
                  ) : null}
                </View>

                <View style={{ gap: spacing.xs }}>
                  <Text variant="footnote" weight="600" tone="secondary">
                    Accent colour
                  </Text>
                  <View style={[styles.chipWrap, { gap: spacing.sm }]}>
                    {BADGE_COLOR_PRESETS.map((hex) => {
                      const selected = draft.badgeColor.trim().toUpperCase() === hex;
                      return (
                        <Pressable
                          key={hex}
                          onPress={() => updateDraft((prev) => ({ ...prev, badgeColor: hex }))}
                          accessibilityRole="button"
                          accessibilityLabel={`Badge colour ${hex}`}
                          accessibilityState={{ selected }}
                          style={[
                            styles.swatchOuter,
                            {
                              borderColor: selected ? colors.text : "transparent",
                            },
                          ]}
                        >
                          <View style={[styles.swatchInner, { backgroundColor: hex }]}>
                            {selected ? <Icon name="checkmark" size={14} color="#FFFFFF" /> : null}
                          </View>
                        </Pressable>
                      );
                    })}
                  </View>
                  <TextField
                    value={draft.badgeColor}
                    onChangeText={(badgeColor) => updateDraft((prev) => ({ ...prev, badgeColor }))}
                    placeholder="#E0501E"
                    autoCapitalize="characters"
                    autoCorrect={false}
                    maxLength={7}
                    accessibilityLabel="Badge hex colour"
                  />
                  {resolved.colorError ? (
                    <Text variant="caption" tone="danger">
                      {resolved.colorError}
                    </Text>
                  ) : null}
                </View>
              </View>
            ) : null}

            {draft.iconKind === "image" ? (
              <View style={{ gap: spacing.xs }}>
                <Text variant="footnote" weight="600" tone="secondary">
                  Server image path
                </Text>
                <TextField
                  value={draft.imagePath}
                  onChangeText={(imagePath) => updateDraft((prev) => ({ ...prev, imagePath }))}
                  placeholder="avatars/ops.png"
                  autoCapitalize="none"
                  autoCorrect={false}
                  accessibilityLabel="Channel icon image path"
                />
                {resolved.imageError ? (
                  <Text variant="caption" tone="danger">
                    {resolved.imageError}
                  </Text>
                ) : (
                  <Text variant="caption" tone="tertiary">
                    Relative image path on your server (e.g. avatars/ops.png).
                  </Text>
                )}
              </View>
            ) : null}
          </View>
        </Section>

        <View style={{ gap: spacing.sm }}>
          <Button
            label={patchMutation.isPending ? "Saving…" : dirty ? "Save changes" : "Saved"}
            onPress={handleSave}
            disabled={!canSave}
            loading={patchMutation.isPending}
            block
          />
          {canReset ? (
            <Button
              label="Reset to defaults"
              variant="secondary"
              onPress={handleReset}
              disabled={patchMutation.isPending}
              block
              accessibilityLabel={`Reset ${roomName} notification settings to defaults`}
            />
          ) : null}
        </View>
      </View>
    </Screen>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  errorBanner: { borderRadius: 12, borderWidth: StyleSheet.hairlineWidth },
  chipWrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  muteStatusRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
  fieldHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  glyphChip: {
    width: minTap,
    height: minTap,
    borderRadius: minTap / 2,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  glyphText: { fontSize: 20, lineHeight: 24 },
  geometryGrid: { flexDirection: "row", flexWrap: "wrap", marginHorizontal: -4 },
  geometryCell: { width: "25%", padding: 4 },
  geometryTile: {
    aspectRatio: 1,
    minHeight: minTap,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  autoSwatch: { alignItems: "center", justifyContent: "center" },
  swatchOuter: {
    width: 36,
    height: 36,
    borderRadius: 18,
    borderWidth: 2,
    padding: 2,
    alignItems: "center",
    justifyContent: "center",
  },
  swatchInner: {
    width: "100%",
    height: "100%",
    borderRadius: 16,
    alignItems: "center",
    justifyContent: "center",
  },
});
