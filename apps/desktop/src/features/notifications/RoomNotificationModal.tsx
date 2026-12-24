import { useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import type {
  KnownNotificationMode,
  NotificationPreview,
  NotificationPriority,
  NotificationSound,
  RoomNotificationIcon,
  RoomNotificationPrefs,
} from "@/api/types.ts";
import {
  Badge,
  Button,
  Dialog,
  IconButton,
  Input,
  ROOM_BADGE_DEFAULT_COLOR,
  ROOM_ICON_PALETTE,
  SegmentedControl,
  Select,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { bytesToBase64DataUrl } from "@/features/fileViewer/fileViewerUtils.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import {
  areRoomNotificationPrefsEqual,
  buildRoomNotificationPatch,
  countGraphemes,
  DEFAULT_ROOM_NOTIFICATION_PREFS,
  effectiveNotificationMode,
  evaluateRoomNotification,
  formatMuteRemaining,
  MAX_CUSTOM_TITLE_CHARS,
  MUTE_DURATION_PRESETS,
  normalizeRoomNotificationPrefs,
  NOTIFICATION_MODE_OPTIONS,
  NOTIFICATION_PREVIEW_OPTIONS,
  NOTIFICATION_PRIORITY_OPTIONS,
  NOTIFICATION_SOUND_OPTIONS,
  notificationSoundLabel,
  PRESET_BADGE_COLORS,
  PRESET_BADGE_GLYPHS,
  priorityToElectronUrgency,
  sanitizeUploadedImagePath,
  validateBadgeColor,
  validateBadgeGlyph,
  validateCustomTitle,
  validateImagePath,
} from "@/state/roomNotifications.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { RoomGeometryMark } from "./RoomGeometryMark.tsx";
import { RoomIconBadge } from "./RoomIconBadge.tsx";
import {
  ROOM_GEOMETRY_SHAPES,
  defaultRoomGeometry,
  defaultRoomGeometryColor,
  parseRoomGeometryShape,
  roomGeometryColorCss,
  roomIconColorId,
  roomGeometryLabel,
  type RoomGeometryShape,
} from "./roomGeometries.ts";
import { playNotificationSoundPreview, primeRoomIconImageCache, resolveRoomNotificationIconDataUrl } from "./roomIconRenderer.ts";

export interface RoomNotificationModalProps {
  roomId: number | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

type IconKindChoice = "geometry" | "badge" | "image";

const MAX_UPLOAD_ICON_BYTES = 5 * 1024 * 1024;

/** No icon is the automatic geometry, so the Geometry picker is where every room starts. */
function toIconKind(icon: RoomNotificationIcon | null | undefined): IconKindChoice {
  if (!icon) return "geometry";
  return icon.kind;
}

function toGeometryShape(icon: RoomNotificationIcon | null | undefined): RoomGeometryShape | null {
  return icon?.kind === "geometry" ? parseRoomGeometryShape(icon.shape) : null;
}

function toGeometryColor(icon: RoomNotificationIcon | null | undefined): string | null {
  return icon?.kind === "geometry" && icon.color ? icon.color.toUpperCase() : null;
}

function toKnownMode(mode: string | undefined): KnownNotificationMode {
  if (mode === "important" || mode === "muted") return mode;
  return "all";
}

function toKnownPriority(priority: string | undefined): "passive" | "normal" | "time_sensitive" {
  if (priority === "passive" || priority === "time_sensitive") return priority;
  return "normal";
}

function toKnownPreview(preview: string | undefined): "full" | "room_only" | "hidden" {
  if (preview === "room_only" || preview === "hidden") return preview;
  return "full";
}

function safeFileSegment(name: string): string {
  const cleaned = name
    .trim()
    .replace(/[^A-Za-z0-9._ -]/g, "-")
    .replace(/\.\.+/g, ".")
    .replace(/^\.+/, "");
  if (!cleaned || !cleaned.includes(".")) return "room-icon.png";
  return cleaned.slice(0, 80);
}

/** Modal editor for per-room notification rules, sound, preview privacy, custom title, and room icon. */
export function RoomNotificationModal({ roomId, open, onOpenChange }: RoomNotificationModalProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();

  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const storeMap = useWorkspace((s) => s.roomNotificationsByRoom);

  const effectiveRoomId = roomId ?? 1;
  const roomRow = state?.rooms?.find((r) => r.id === effectiveRoomId);
  const roomName = roomRow?.name ?? (effectiveRoomId === 1 ? "OpenSecond" : `Room #${effectiveRoomId}`);

  const storePrefs = useMemo(() => {
    const raw =
      storeMap[effectiveRoomId] ??
      roomRow?.notifications ??
      (state?.room === effectiveRoomId ? state.roomNotifications : null) ??
      DEFAULT_ROOM_NOTIFICATION_PREFS;
    return normalizeRoomNotificationPrefs(raw);
  }, [effectiveRoomId, roomRow?.notifications, state?.room, state?.roomNotifications, storeMap]);

  const [baseline, setBaseline] = useState<RoomNotificationPrefs>(storePrefs);
  const [mode, setMode] = useState<KnownNotificationMode>(() => toKnownMode(storePrefs.mode));
  const [mutedUntil, setMutedUntil] = useState<number | undefined>(() => storePrefs.mutedUntil ?? undefined);
  const [activePresetId, setActivePresetId] = useState<string | null>(() =>
    storePrefs.mode === "muted" && !storePrefs.mutedUntil ? "forever" : null,
  );
  const [priority, setPriority] = useState<NotificationPriority>(() => toKnownPriority(storePrefs.priority));
  const [sound, setSound] = useState<NotificationSound>(() => storePrefs.sound ?? "default");
  const [preview, setPreview] = useState<NotificationPreview>(() => toKnownPreview(storePrefs.preview));
  const [customTitleInput, setCustomTitleInput] = useState<string>(() => storePrefs.customTitle ?? "");
  const [iconKind, setIconKind] = useState<IconKindChoice>(() => toIconKind(storePrefs.icon));
  const [badgeGlyph, setBadgeGlyph] = useState<string>(() =>
    storePrefs.icon?.kind === "badge" ? storePrefs.icon.glyph : PRESET_BADGE_GLYPHS[0],
  );
  const [badgeColor, setBadgeColor] = useState<string>(() =>
    storePrefs.icon?.kind === "badge" ? storePrefs.icon.color : PRESET_BADGE_COLORS[0],
  );
  const [imagePath, setImagePath] = useState<string>(() => (storePrefs.icon?.kind === "image" ? storePrefs.icon.path : ""));
  /** `null` keeps the room's automatic geometry. */
  const [geometryShape, setGeometryShape] = useState<RoomGeometryShape | null>(() => toGeometryShape(storePrefs.icon));
  /** `null` paints the geometry in the room's automatic palette hue. */
  const [geometryColor, setGeometryColor] = useState<string | null>(() => toGeometryColor(storePrefs.icon));
  const [uploadedPreviewUrl, setUploadedPreviewUrl] = useState<string | null>(null);
  const [uploadingImage, setUploadingImage] = useState(false);
  const [saving, setSaving] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const hydrateFromPrefs = (prefs: RoomNotificationPrefs) => {
    const norm = normalizeRoomNotificationPrefs(prefs);
    setBaseline(norm);
    setMode(toKnownMode(norm.mode));
    setMutedUntil(norm.mutedUntil ?? undefined);
    setActivePresetId(norm.mode === "muted" && norm.mutedUntil == null ? "forever" : null);
    setPriority(toKnownPriority(norm.priority));
    setSound(norm.sound ?? "default");
    setPreview(toKnownPreview(norm.preview));
    setCustomTitleInput(norm.customTitle ?? "");
    setIconKind(toIconKind(norm.icon));
    if (norm.icon?.kind === "badge") {
      setBadgeGlyph(norm.icon.glyph);
      setBadgeColor(norm.icon.color);
    } else {
      setBadgeGlyph(PRESET_BADGE_GLYPHS[0]);
      setBadgeColor(PRESET_BADGE_COLORS[0]);
    }
    if (norm.icon?.kind === "image") {
      setImagePath(norm.icon.path);
    } else {
      setImagePath("");
    }
    setGeometryShape(toGeometryShape(norm.icon));
    setGeometryColor(toGeometryColor(norm.icon));
    setUploadedPreviewUrl(null);
    setSubmitError(null);
  };

  // Re-initialize form when opening or switching target room
  useEffect(() => {
    if (!open || roomId === null) return;
    hydrateFromPrefs(storePrefs);
    if (connectionMode !== "preview") {
      store
        .getState()
        .loadRoomNotifications(roomId)
        .catch(() => undefined);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- hydrate cleanly on open/room change only
  }, [open, roomId]);

  const titleCheck = useMemo(() => validateCustomTitle(customTitleInput), [customTitleInput]);
  const glyphCheck = useMemo(() => validateBadgeGlyph(badgeGlyph), [badgeGlyph]);
  const colorCheck = useMemo(() => validateBadgeColor(badgeColor), [badgeColor]);
  const imageCheck = useMemo(() => validateImagePath(imagePath), [imagePath]);

  const hasFieldError =
    !titleCheck.ok || (iconKind === "badge" && (!glyphCheck.ok || !colorCheck.ok)) || (iconKind === "image" && !imageCheck.ok);

  const autoShape = defaultRoomGeometry(String(effectiveRoomId));
  const autoColor = defaultRoomGeometryColor(String(effectiveRoomId));
  const pickedColorId = roomIconColorId(geometryColor);
  const geometryColorCss = roomGeometryColorCss(geometryColor, String(effectiveRoomId));
  const geometryColorLabel =
    geometryColor === null
      ? `Auto (${ROOM_ICON_PALETTE.find((c) => c.id === autoColor)!.label})`
      : (ROOM_ICON_PALETTE.find((c) => c.id === pickedColorId)?.label ?? "Custom");

  const draftPrefs = useMemo<RoomNotificationPrefs>(() => {
    let icon: RoomNotificationIcon | undefined;
    if (iconKind === "geometry") {
      // The automatic geometry in its automatic hue is no icon at all: nothing to store.
      if (geometryShape !== null || geometryColor !== null) {
        icon = { kind: "geometry", shape: geometryShape ?? autoShape, ...(geometryColor ? { color: geometryColor } : {}) };
      }
    } else if (iconKind === "badge") {
      icon = {
        kind: "badge",
        glyph: glyphCheck.ok ? glyphCheck.value : badgeGlyph.trim(),
        color: colorCheck.ok ? colorCheck.value : badgeColor.trim(),
      };
    } else if (iconKind === "image") {
      icon = {
        kind: "image",
        path: imageCheck.ok ? imageCheck.value : imagePath.trim(),
      };
    }
    return normalizeRoomNotificationPrefs({
      mode,
      ...(mode === "muted" && mutedUntil !== undefined ? { mutedUntil } : {}),
      priority,
      sound,
      preview,
      ...(titleCheck.ok && titleCheck.value ? { customTitle: titleCheck.value } : {}),
      ...(icon ? { icon } : {}),
    });
  }, [
    autoShape,
    badgeColor,
    badgeGlyph,
    geometryColor,
    geometryShape,
    colorCheck,
    glyphCheck,
    iconKind,
    imageCheck,
    imagePath,
    mode,
    mutedUntil,
    preview,
    priority,
    sound,
    titleCheck,
  ]);

  const isDirty = useMemo(() => !areRoomNotificationPrefsEqual(baseline, draftPrefs), [baseline, draftPrefs]);

  // Keep open non-dirty modal synced if SSE updates arrive from another device
  useEffect(() => {
    if (!open || roomId === null || isDirty) return;
    if (!areRoomNotificationPrefsEqual(baseline, storePrefs)) {
      hydrateFromPrefs(storePrefs);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- sync cleanly only on external store changes
  }, [storePrefs]);

  const effectiveMode = effectiveNotificationMode(draftPrefs);
  const muteRemainingLabel = formatMuteRemaining(draftPrefs);

  const previewNotification = useMemo(() => {
    const samplePrefs: RoomNotificationPrefs = {
      ...draftPrefs,
      mode: "all",
      mutedUntil: undefined,
    };
    return evaluateRoomNotification({
      prefs: samplePrefs,
      importance: "normal",
      roomId: effectiveRoomId,
      roomName,
      senderLabel: state?.emberName?.name ?? "Ember",
      body: "Build finished and ready for your review.",
      deepLink: `opensecond://room/${effectiveRoomId}`,
      quietHoursActive: false,
    });
  }, [draftPrefs, effectiveRoomId, roomName, state?.emberName?.name]);

  const handleModeChange = (nextMode: KnownNotificationMode) => {
    setMode(nextMode);
    if (nextMode !== "muted") {
      setMutedUntil(undefined);
      setActivePresetId(null);
    } else if (mutedUntil === undefined) {
      setActivePresetId("forever");
    }
  };

  const handleMutePreset = (presetId: string, durationSecs: number | null) => {
    setMode("muted");
    setActivePresetId(presetId);
    if (durationSecs === null) {
      setMutedUntil(undefined);
    } else {
      setMutedUntil(Math.floor(Date.now() / 1000) + durationSecs);
    }
  };

  const handleSoundChange = (nextSound: string) => {
    setSound(nextSound);
  };

  const handleReset = () => {
    const def = normalizeRoomNotificationPrefs(DEFAULT_ROOM_NOTIFICATION_PREFS);
    setMode("all");
    setMutedUntil(undefined);
    setActivePresetId(null);
    setPriority(toKnownPriority(def.priority));
    setSound(def.sound ?? "default");
    setPreview(toKnownPreview(def.preview));
    setCustomTitleInput("");
    setIconKind("geometry");
    setGeometryShape(null);
    setGeometryColor(null);
    setUploadedPreviewUrl(null);
    setSubmitError(null);
  };

  const handleUploadImage = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    if (file.size > MAX_UPLOAD_ICON_BYTES) {
      pushToast({ title: "Image must be 5 MB or smaller", tone: "danger" });
      return;
    }
    setUploadingImage(true);
    setSubmitError(null);
    try {
      const buf = await file.arrayBuffer();
      const u8 = new Uint8Array(buf);
      const mime = file.type || "image/png";
      const dataUrl = bytesToBase64DataUrl(u8, mime);
      const client = store.getState().getClient();
      if (client && connectionMode !== "preview") {
        const uploaded = await client.uploadFile(u8, file.name, mime);
        const relPath = sanitizeUploadedImagePath(uploaded.url);
        if (!relPath) {
          throw new Error("Uploaded image path could not be validated.");
        }
        primeRoomIconImageCache(relPath, client.getBaseUrl(), dataUrl);
        setImagePath(relPath);
        setUploadedPreviewUrl(dataUrl);
      } else {
        const relPath = `avatars/${safeFileSegment(file.name)}`;
        primeRoomIconImageCache(relPath, "preview", dataUrl);
        setImagePath(relPath);
        setUploadedPreviewUrl(dataUrl);
      }
      setIconKind("image");
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : "Failed to upload icon image");
    } finally {
      setUploadingImage(false);
    }
  };

  const handleTestNotification = () => {
    if (!previewNotification) return;
    const bridge = getDesktopBridge();
    const client = store.getState().getClient();
    const iconForTest = draftPrefs.preview === "hidden" ? null : (draftPrefs.icon ?? null);

    resolveRoomNotificationIconDataUrl(iconForTest, client)
      .then((iconDataUrl) =>
        bridge.shell.notify({
          title: previewNotification.title,
          body: previewNotification.body,
          deepLink: `opensecond://room/${effectiveRoomId}`,
          silent: draftPrefs.sound === "silent",
          urgency: priorityToElectronUrgency(draftPrefs.priority ?? "normal"),
          sound: draftPrefs.sound,
          icon: iconForTest,
          iconDataUrl: iconDataUrl ?? uploadedPreviewUrl,
        }),
      )
      .then(() => {
        pushToast({ title: `Sent test notification for ${roomName}`, tone: "info" });
      })
      .catch(() => undefined);
  };

  const handleSave = async () => {
    if (hasFieldError || saving) return;
    const patch = buildRoomNotificationPatch(baseline, draftPrefs);
    setSaving(true);
    setSubmitError(null);
    try {
      await store.getState().updateRoomNotifications(effectiveRoomId, patch);
      pushToast({ title: `Updated notifications for ${roomName}`, tone: "success" });
      onOpenChange(false);
    } catch (err) {
      setSubmitError(err instanceof Error ? err.message : "Failed to save channel notification settings");
    } finally {
      setSaving(false);
    }
  };

  const titleCharCount = countGraphemes(customTitleInput.trim());

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      title={`Channel icon & notifications · ${roomName}`}
      description="Choose the channel's emblem, delivery rules, alert sound and banner privacy across Desktop and Mobile."
      footer={
        <div className="flex w-full items-center justify-between gap-3">
          <Button
            size="sm"
            variant="ghost"
            data-testid="room-notif-reset-btn"
            onClick={handleReset}
            iconLeft={<Icon name="rotate-ccw" className="h-3.5 w-3.5" />}
          >
            Reset to defaults
          </Button>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              data-testid="room-notif-save-btn"
              disabled={!isDirty || hasFieldError || saving}
              loading={saving}
              onClick={() => {
                handleSave().catch(() => undefined);
              }}
            >
              Save changes
            </Button>
          </div>
        </div>
      }
    >
      <div data-testid="room-notification-modal" className="flex flex-col gap-4">
        {/* Live Notification Preview Card */}
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">
              Live notification preview
            </span>
            <Button
              size="sm"
              variant="ghost"
              data-testid="room-notif-test-btn"
              onClick={handleTestNotification}
              iconLeft={<Icon name="send" className="h-3 w-3" />}
            >
              Send test
            </Button>
          </div>
          <div
            data-testid="room-notif-preview-card"
            className={cn(
              "flex items-start gap-3 rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3 shadow-[var(--eh-shadow-sm)] transition-opacity",
              effectiveMode === "muted" && "opacity-75",
            )}
          >
            <RoomIconBadge
              icon={draftPrefs.preview === "hidden" ? null : (draftPrefs.icon ?? null)}
              roomName={roomName}
              roomKey={String(effectiveRoomId)}
              size="lg"
              previewDataUrl={draftPrefs.preview === "hidden" ? null : uploadedPreviewUrl}
            />
            <div className="flex min-w-0 flex-1 flex-col gap-1">
              <div className="flex items-center justify-between gap-2">
                <span data-testid="room-notif-preview-title" className="truncate text-list font-semibold text-[var(--eh-text)]">
                  {previewNotification?.title ?? roomName}
                </span>
                <span className="shrink-0 text-micro text-[var(--eh-text-faint)]">now</span>
              </div>
              <p data-testid="room-notif-preview-body" className="line-clamp-2 text-caption leading-snug text-[var(--eh-text-muted)]">
                {previewNotification?.body ?? "New message"}
              </p>
              <div className="mt-1 flex flex-wrap items-center gap-1.5">
                {effectiveMode === "muted" && (
                  <Badge tone="warn" variant="soft" icon={<Icon name="bell-off" className="h-3 w-3" />}>
                    Muted{muteRemainingLabel ? ` · ${muteRemainingLabel}` : ""}
                  </Badge>
                )}
                {effectiveMode === "important" && (
                  <Badge tone="accent" variant="soft" icon={<Icon name="bell-ring" className="h-3 w-3" />}>
                    Important only
                  </Badge>
                )}
                {effectiveMode === "all" && (
                  <Badge tone="neutral" variant="soft" icon={<Icon name="bell" className="h-3 w-3" />}>
                    All messages
                  </Badge>
                )}
                {draftPrefs.priority === "time_sensitive" && (
                  <Badge tone="danger" variant="soft">
                    Time-Sensitive
                  </Badge>
                )}
                {draftPrefs.priority === "passive" && (
                  <Badge tone="neutral" variant="outline">
                    Passive
                  </Badge>
                )}
                {draftPrefs.sound === "silent" ? (
                  <Badge tone="neutral" variant="outline">
                    Silent
                  </Badge>
                ) : draftPrefs.sound !== "default" ? (
                  <Badge tone="info" variant="soft">
                    Sound: {notificationSoundLabel(draftPrefs.sound ?? "default")}
                  </Badge>
                ) : null}
              </div>
            </div>
          </div>
        </div>

        {/* Room Icon Customization */}
        <div className="flex flex-col gap-2.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="text-caption font-medium text-[var(--eh-text)]">Channel icon</div>
            <SegmentedControl<IconKindChoice>
              size="sm"
              aria-label="Channel icon type"
              value={iconKind}
              onChange={(next) => setIconKind(next)}
              options={[
                { value: "geometry", label: "Geometry" },
                { value: "badge", label: "Badge" },
                { value: "image", label: "Image" },
              ]}
            />
          </div>

          {iconKind === "geometry" && (
            <div data-testid="room-geometry-picker" className="flex flex-col gap-3 sm:flex-row sm:items-start">
              <div role="group" aria-label="Channel geometry" className="grid w-fit shrink-0 grid-cols-4 gap-1.5">
                {ROOM_GEOMETRY_SHAPES.map((shape) => (
                  <button
                    key={shape}
                    type="button"
                    data-testid={`room-geometry-${shape}`}
                    aria-label={`Geometry ${roomGeometryLabel(shape)}`}
                    aria-pressed={(geometryShape ?? autoShape) === shape}
                    title={roomGeometryLabel(shape)}
                    onClick={() => setGeometryShape(shape)}
                    className={cn(
                      "flex h-11 w-11 items-center justify-center rounded-[var(--eh-radius-md)] border active:scale-95",
                      (geometryShape ?? autoShape) === shape
                        ? "border-[var(--eh-text)] bg-[var(--eh-selected-bg)]"
                        : "border-transparent hover:bg-[var(--eh-hover)]",
                    )}
                  >
                    <RoomGeometryMark shape={shape} size={24} color={geometryColorCss} />
                  </button>
                ))}
              </div>

              <div className="flex min-w-0 flex-1 flex-col gap-2">
                <span data-testid="room-geometry-name" className="text-list font-medium text-[var(--eh-text)]">
                  {roomGeometryLabel(geometryShape ?? autoShape)}
                  <span className="font-normal text-[var(--eh-text-muted)]">
                    {geometryShape === null ? " · automatic" : ""}
                    {" · "}
                    {geometryColorLabel}
                  </span>
                </span>
                <div role="group" aria-label="Channel icon colour" className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    data-testid="room-geometry-color-auto"
                    aria-pressed={geometryColor === null}
                    onClick={() => setGeometryColor(null)}
                    className={cn(
                      "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium",
                      geometryColor === null
                        ? "border-[var(--eh-text)] text-[var(--eh-text)]"
                        : "border-[var(--eh-border)] text-[var(--eh-text-muted)]",
                    )}
                  >
                    <span aria-hidden="true" className="h-3 w-3 rounded-full" style={{ backgroundColor: `var(--eh-room-${autoColor})` }} />
                    Auto
                  </button>
                  {ROOM_ICON_PALETTE.map((hue) => (
                    <button
                      key={hue.id}
                      type="button"
                      data-testid={`room-geometry-color-${hue.id}`}
                      aria-label={`${hue.label} colour`}
                      aria-pressed={pickedColorId === hue.id}
                      title={hue.label}
                      onClick={() => setGeometryColor(hue.deep)}
                      style={{ backgroundColor: `var(--eh-room-${hue.id})` }}
                      className={cn(
                        "h-6 w-6 rounded-full active:scale-90",
                        pickedColorId === hue.id && "ring-2 ring-[var(--eh-text)] ring-offset-2 ring-offset-[var(--eh-bg)]",
                      )}
                    />
                  ))}
                </div>
                {geometryShape !== null && (
                  <button
                    type="button"
                    data-testid="room-geometry-auto"
                    onClick={() => setGeometryShape(null)}
                    className="w-fit text-caption text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                  >
                    Use automatic ({roomGeometryLabel(autoShape)})
                  </button>
                )}
              </div>
            </div>
          )}

          {iconKind === "badge" && (
            <div className="flex flex-col gap-3">
              <div className="flex flex-col gap-1.5">
                <span className="text-caption font-medium text-[var(--eh-text-muted)]">Glyph or emoji</span>
                <div className="flex flex-wrap items-center gap-1.5">
                  {PRESET_BADGE_GLYPHS.map((glyph) => {
                    const selected = badgeGlyph.trim() === glyph;
                    return (
                      <button
                        key={glyph}
                        type="button"
                        aria-label={`Select glyph ${glyph}`}
                        aria-pressed={selected}
                        onClick={() => setBadgeGlyph(glyph)}
                        className={cn(
                          "flex h-8 w-8 items-center justify-center rounded-[var(--eh-radius-sm)] border text-chat transition-colors",
                          selected
                            ? "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)]"
                            : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] hover:bg-[var(--eh-hover)]",
                        )}
                      >
                        {glyph}
                      </button>
                    );
                  })}
                  <div className="w-[104px]">
                    <Input
                      inputSize="sm"
                      aria-label="Custom badge glyph"
                      value={badgeGlyph}
                      onChange={(e) => setBadgeGlyph(e.target.value)}
                      placeholder="🔥"
                      error={!glyphCheck.ok ? glyphCheck.error : undefined}
                    />
                  </div>
                </div>
                {!glyphCheck.ok && <p className="text-caption text-[var(--eh-danger-text)]">{glyphCheck.error}</p>}
              </div>

              <div className="flex flex-col gap-1.5">
                <span className="text-caption font-medium text-[var(--eh-text-muted)]">Accent color</span>
                <div className="flex flex-wrap items-center gap-2">
                  {PRESET_BADGE_COLORS.map((hex) => {
                    const selected = badgeColor.trim().toUpperCase() === hex;
                    return (
                      <button
                        key={hex}
                        type="button"
                        aria-label={`Select color ${hex}`}
                        aria-pressed={selected}
                        onClick={() => setBadgeColor(hex)}
                        style={{ backgroundColor: hex }}
                        className={cn(
                          "h-6 w-6 rounded-full border border-black/15 transition-transform",
                          selected && "scale-110 ring-2 ring-[var(--eh-text)] ring-offset-2 ring-offset-[var(--eh-bg)]",
                        )}
                      />
                    );
                  })}
                  <input
                    type="color"
                    aria-label="Pick custom badge color"
                    value={colorCheck.ok ? colorCheck.value : ROOM_BADGE_DEFAULT_COLOR}
                    onChange={(e) => setBadgeColor(e.target.value.toUpperCase())}
                    className="h-7 w-8 cursor-pointer rounded border border-[var(--eh-border)] bg-transparent p-0.5"
                  />
                  <div className="w-[116px]">
                    <Input
                      inputSize="sm"
                      monospace
                      aria-label="Custom hex color"
                      value={badgeColor}
                      onChange={(e) => setBadgeColor(e.target.value)}
                      placeholder={ROOM_BADGE_DEFAULT_COLOR}
                      error={!colorCheck.ok ? colorCheck.error : undefined}
                    />
                  </div>
                </div>
                {!colorCheck.ok && <p className="text-caption text-[var(--eh-danger-text)]">{colorCheck.error}</p>}
              </div>
            </div>
          )}

          {iconKind === "image" && (
            <div className="flex flex-col gap-2">
              <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
                <Input
                  label="Relative image path"
                  value={imagePath}
                  onChange={(e) => setImagePath(e.target.value)}
                  onClear={() => {
                    setImagePath("");
                    setUploadedPreviewUrl(null);
                  }}
                  placeholder="avatars/room.png"
                  error={
                    !imageCheck.ok && imagePath.trim().length > 0
                      ? imageCheck.error
                      : imagePath.trim().length === 0
                        ? "Enter or upload an image icon."
                        : undefined
                  }
                />
                <input
                  ref={fileInputRef}
                  type="file"
                  accept="image/png,image/jpeg,image/webp,image/gif"
                  data-testid="room-notif-image-file-input"
                  className="hidden"
                  onChange={(e) => {
                    handleUploadImage(e).catch(() => undefined);
                  }}
                />
                <Button
                  size="md"
                  variant="secondary"
                  loading={uploadingImage}
                  onClick={() => fileInputRef.current?.click()}
                  iconLeft={<Icon name="image-plus" className="h-3.5 w-3.5" />}
                >
                  Upload image…
                </Button>
              </div>
            </div>
          )}
        </div>

        {/* Delivery Mode + Mute Duration Presets */}
        <div className="flex flex-col gap-2">
          <div className="text-caption font-medium text-[var(--eh-text)]">Delivery mode</div>
          <SegmentedControl<KnownNotificationMode>
            fullWidth
            aria-label="Notification delivery mode"
            value={mode}
            onChange={handleModeChange}
            options={NOTIFICATION_MODE_OPTIONS.map((opt) => ({ value: opt.value, label: opt.label }))}
          />
          <p className="text-caption text-[var(--eh-text-muted)]">
            {NOTIFICATION_MODE_OPTIONS.find((opt) => opt.value === mode)?.description}
          </p>

          {mode === "muted" && (
            <div className="flex flex-col gap-1.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5">
              <div className="flex items-center justify-between text-caption font-medium text-[var(--eh-text-muted)]">
                <span>Mute duration</span>
                {muteRemainingLabel && <span className="text-[var(--eh-warn-text)]">{muteRemainingLabel}</span>}
              </div>
              <div className="flex flex-wrap gap-1.5">
                {MUTE_DURATION_PRESETS.map((preset) => {
                  const selected =
                    activePresetId === preset.id || (preset.durationSecs === null && mutedUntil === undefined && activePresetId === null);
                  return (
                    <button
                      key={preset.id}
                      type="button"
                      data-testid={`mute-preset-${preset.id}`}
                      aria-pressed={selected}
                      onClick={() => handleMutePreset(preset.id, preset.durationSecs)}
                      className={cn(
                        "rounded-[var(--eh-radius-sm)] border px-2.5 py-1 text-caption font-medium transition-colors",
                        selected
                          ? "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)]"
                          : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
                      )}
                    >
                      {preset.label}
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        {/* Urgency */}
        <div className="flex flex-col gap-1.5">
          <div className="text-caption font-medium text-[var(--eh-text)]">Urgency</div>
          <SegmentedControl<"passive" | "normal" | "time_sensitive">
            fullWidth
            aria-label="Notification urgency"
            value={toKnownPriority(priority)}
            onChange={(next) => setPriority(next)}
            options={NOTIFICATION_PRIORITY_OPTIONS.map((opt) => ({ value: opt.value, label: opt.label }))}
          />
          <p className="text-caption text-[var(--eh-text-muted)]">
            {NOTIFICATION_PRIORITY_OPTIONS.find((opt) => opt.value === toKnownPriority(priority))?.description}
          </p>
        </div>

        {/* Sound & Preview */}
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex items-end gap-2">
            <Select
              label="Sound"
              value={sound}
              onChange={handleSoundChange}
              options={NOTIFICATION_SOUND_OPTIONS.map((opt) => ({ value: opt.value, label: opt.label }))}
            />
            <IconButton
              size="lg"
              variant="secondary"
              aria-label="Preview alert sound"
              tooltip={sound === "silent" ? "Silent" : "Preview sound"}
              disabled={sound === "silent"}
              onClick={() => {
                playNotificationSoundPreview(sound);
              }}
              icon={<Icon name="volume" className="h-4 w-4" />}
            />
          </div>

          <Select
            label="Banner preview"
            value={preview}
            onChange={(val) => setPreview(val)}
            options={NOTIFICATION_PREVIEW_OPTIONS.map((opt) => ({
              value: opt.value,
              label: opt.label,
              description: opt.description,
            }))}
          />
        </div>

        {/* Custom Title */}
        <Input
          label="Custom title (optional)"
          value={customTitleInput}
          onChange={(e) => setCustomTitleInput(e.target.value)}
          onClear={() => setCustomTitleInput("")}
          placeholder={roomName}
          error={!titleCheck.ok ? titleCheck.error : undefined}
          hint={`Overrides the room name in banners (${titleCharCount}/${MAX_CUSTOM_TITLE_CHARS}).`}
        />

        {submitError && (
          <div
            role="alert"
            className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {submitError}
          </div>
        )}
      </div>
    </Dialog>
  );
}
