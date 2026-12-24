import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { ActivityIndicator, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { RoomTargetPage } from "@/api";
import { api } from "@/services";
import { useRoomTarget, useSetRoomTarget } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { minTap, useTheme } from "@/theme";
import { Button, Icon, PickChip, Text, TextField, Toggle } from "@/ui";
import { autoTargetChange, autoTargetLabel, folderSuggestions, pinTargetChange } from "./target";

/**
 * Bottom sheet for picking a room's execution target (`Auto` or pinning a hut, folder, and optional git worktree).
 */
export function TargetSheet({
  visible,
  room,
  roomName,
  onClose,
}: {
  visible: boolean;
  room: number;
  roomName: string;
  onClose: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const page = useRoomTarget(room, visible);
  const save = useSetRoomTarget(room);
  const close = () => {
    save.reset();
    onClose();
  };

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        style={{
          backgroundColor: colors.surface,
          borderTopLeftRadius: radius.lg,
          borderTopRightRadius: radius.lg,
          paddingTop: spacing.md,
          paddingBottom: insets.bottom + spacing.md,
          gap: spacing.xs,
          maxHeight: "82%",
        }}
      >
        <View style={{ paddingHorizontal: spacing.lg, gap: 2, paddingBottom: spacing.xs }}>
          <Text variant="headline" numberOfLines={1}>
            Run target in {roomName}
          </Text>
          <Text variant="footnote" tone="secondary">
            Chooses whether turns run on Home or a pinned device.
          </Text>
        </View>
        {page.data ? (
          page.data.pinnable ? (
            <TargetSheetForm
              key={`${room}-${typeof page.data.target === "string" ? "auto" : page.data.target.machine}`}
              page={page.data}
              busy={save.isPending}
              errorMessage={save.isError ? save.error.message : null}
              onSave={(change) => save.mutate(change, { onSuccess: close })}
            />
          ) : (
            <View style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.md, gap: spacing.md }}>
              <Text tone="secondary">{page.data.why ?? "This channel stays on the server."}</Text>
              <Button label="OK" onPress={close} />
            </View>
          )
        ) : page.isError ? (
          <Text tone="danger" style={{ padding: spacing.lg }}>
            {page.error.message}
          </Text>
        ) : (
          <ActivityIndicator color={colors.accent} style={{ padding: spacing.lg }} />
        )}
      </View>
    </Modal>
  );
}

function TargetSheetForm({
  page,
  busy,
  errorMessage,
  onSave,
}: {
  page: RoomTargetPage;
  busy: boolean;
  errorMessage: string | null;
  onSave: (change: NonNullable<ReturnType<typeof pinTargetChange>> | ReturnType<typeof autoTargetChange>) => void;
}) {
  const { colors, spacing } = useTheme();
  const initialPinned = typeof page.target === "object" ? page.target : null;
  const [machine, setMachine] = useState<string | null>(initialPinned?.machine ?? null);
  const [cwd, setCwd] = useState<string>(initialPinned?.cwd ?? "~/");
  const [worktree, setWorktree] = useState<boolean>(initialPinned?.worktree ?? false);

  const folders = useQuery({
    queryKey: queryKeys.folders(machine ?? ""),
    queryFn: () => api.sessions.folders(machine ?? "", undefined),
    enabled: machine !== null && machine !== "",
  });
  const suggestions = folderSuggestions(folders.data).slice(0, 6);
  const isAuto = machine === null && page.target === "auto";
  const pendingChange = machine ? pinTargetChange(machine, cwd, worktree) : null;

  return (
    <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ gap: spacing.sm, paddingBottom: spacing.sm }}>
      <Pressable
        onPress={() => onSave(autoTargetChange())}
        disabled={busy}
        accessibilityRole="radio"
        accessibilityState={{ checked: isAuto }}
        style={({ pressed }) => [
          styles.row,
          { paddingHorizontal: spacing.lg, paddingVertical: spacing.sm, backgroundColor: pressed ? colors.surfaceRaised : "transparent" },
        ]}
      >
        <View style={styles.text}>
          <Text tone={isAuto ? "accent" : "primary"} weight={isAuto ? "600" : undefined}>
            {autoTargetLabel(page)}
          </Text>
          <Text variant="footnote" tone="secondary">
            Runs on the project default or the server
          </Text>
        </View>
        {isAuto ? <Icon name="checkmark" size={20} color={colors.accent} /> : null}
      </Pressable>

      <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.lg, paddingTop: spacing.xs }}>
        DEVICES
      </Text>
      {(page.huts?.length ?? 0) === 0 ? (
        <Text variant="footnote" tone="secondary" style={{ paddingHorizontal: spacing.lg }}>
          No devices connected yet.
        </Text>
      ) : (
        (page.huts ?? []).map((hut) => {
          const picked = machine === hut.machine;
          return (
            <Pressable
              key={hut.machine}
              onPress={() => {
                setMachine(hut.machine);
                if (initialPinned?.machine === hut.machine) setCwd(initialPinned.cwd);
                else if (cwd.trim() === "") setCwd("~/");
              }}
              style={({ pressed }) => [
                styles.row,
                {
                  gap: spacing.sm,
                  paddingHorizontal: spacing.lg,
                  paddingVertical: spacing.sm,
                  backgroundColor: pressed || picked ? colors.surfaceRaised : "transparent",
                },
              ]}
            >
              <View style={[styles.dot, { backgroundColor: hut.online ? colors.done : colors.warning }]} />
              <View style={styles.text}>
                <Text tone={picked ? "accent" : "primary"} weight={picked ? "600" : undefined} numberOfLines={1}>
                  {hut.label}
                </Text>
                {!hut.online ? (
                  <Text variant="footnote" tone="warning">
                    Offline
                  </Text>
                ) : null}
              </View>
              {picked ? <Icon name="checkmark" size={20} color={colors.accent} /> : null}
            </Pressable>
          );
        })
      )}

      {machine ? (
        <View style={{ paddingHorizontal: spacing.lg, paddingTop: spacing.sm, gap: spacing.sm }}>
          <Text variant="caption" tone="tertiary">
            FOLDER ON DEVICE
          </Text>
          <TextField
            value={cwd}
            onChangeText={setCwd}
            placeholder="~/repo"
            autoCapitalize="none"
            autoCorrect={false}
            accessibilityLabel="Folder on device"
          />
          {suggestions.length > 0 ? (
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {suggestions.map((path) => (
                <PickChip
                  key={path}
                  label={path}
                  selected={cwd.trim() === path}
                  onPress={() => setCwd(path)}
                  accessibilityLabel={`Folder ${path}`}
                />
              ))}
            </View>
          ) : null}
          <View style={[styles.row, { justifyContent: "space-between", minHeight: minTap }]}>
            <Text variant="callout">Use its own git worktree</Text>
            <Toggle value={worktree} onChange={setWorktree} label="Use its own git worktree" />
          </View>
          <Button
            label="Pin here"
            disabled={pendingChange === null || busy}
            loading={busy}
            onPress={() => {
              if (pendingChange) onSave(pendingChange);
            }}
          />
        </View>
      ) : null}

      {errorMessage ? (
        <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.lg }}>
          {errorMessage}
        </Text>
      ) : null}
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  row: { minHeight: minTap + 4, flexDirection: "row", alignItems: "center" },
  text: { flex: 1, gap: 2 },
  dot: { width: 8, height: 8, borderRadius: 4 },
});
