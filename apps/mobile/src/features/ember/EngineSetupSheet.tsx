import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { ActivityIndicator, Linking, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { EngineSetupJob, RoomTarget } from "@/api";
import { inBackground } from "@/log";
import { api } from "@/services";
import { useSetRoomTarget } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import { Button, Icon, Text } from "@/ui";
import { engineLabel, followSetup, outcomeLine, setupIntro, stepIcon, type SetupTarget } from "./engineSetup";
import { pinTargetChange } from "./target";

/**
 * Sets Gemini or Claude up on a device for you, from the model picker: the steps live as Ember does them, a sign-in in
 * the browser when one is needed, and the model unlocked once it is ready. Or: use another device that already runs it.
 */
export function EngineSetupSheet({
  target,
  room,
  roomTarget,
  onClose,
}: {
  /** The setup to offer; null: the sheet is closed. */
  target: SetupTarget | null;
  room: number;
  /** The room's target now: the folder it keeps when it moves to the other device. */
  roomTarget?: RoomTarget;
  onClose: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const client = useQueryClient();
  const moveRoom = useSetRoomTarget(room);
  const [job, setJob] = useState<EngineSetupJob | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [following, setFollowing] = useState(false);
  const cancel = useRef<(() => void) | null>(null);

  const stop = () => {
    cancel.current?.();
    cancel.current = null;
  };
  useEffect(() => stop, []);

  const close = () => {
    stop();
    setJob(null);
    setError(null);
    setFollowing(false);
    moveRoom.reset();
    onClose();
  };

  const start = () => {
    if (!target) return;
    stop();
    setJob(null);
    setError(null);
    setFollowing(true);
    const run = followSetup({
      start: () => api.engineSetup.start(target.machine, target.engine),
      poll: (last) => api.engineSetup.job(last.machine, last.jobId),
      onJob: (next) => {
        setJob(next);
        if (next.state === "ready") {
          // The model is free to pick now: the room's page says so once read again.
          inBackground(client.invalidateQueries({ queryKey: queryKeys.roomTarget(room) }), "EngineSetup: roomTarget");
          inBackground(client.invalidateQueries({ queryKey: queryKeys.providers }), "EngineSetup: providers");
          inBackground(client.invalidateQueries({ queryKey: queryKeys.pools }), "EngineSetup: pools");
        }
      },
      onError: (cause) => setError(cause instanceof Error ? cause.message : "Something went wrong."),
    });
    cancel.current = run.cancel;
    inBackground(
      run.done.finally(() => setFollowing(false)),
      "EngineSetup: follow",
    );
  };

  const switchDevice = () => {
    if (!target?.fallbackMachine) return;
    const pinned = roomTarget && roomTarget !== "auto" ? roomTarget : null;
    const change = pinTargetChange(target.fallbackMachine, pinned?.cwd ?? "~/", pinned?.worktree ?? false);
    if (change) moveRoom.mutate(change, { onSuccess: close });
  };

  const name = target ? engineLabel(target.engine) : "";
  const outcome = job ? outcomeLine(job) : null;
  const started = job !== null || following;

  return (
    <Modal visible={target !== null} transparent animationType="slide" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        style={{
          backgroundColor: colors.surface,
          borderTopLeftRadius: radius.lg,
          borderTopRightRadius: radius.lg,
          paddingTop: spacing.md,
          paddingBottom: insets.bottom + spacing.md,
          maxHeight: "82%",
        }}
      >
        <ScrollView contentContainerStyle={{ paddingHorizontal: spacing.lg, gap: spacing.md, paddingBottom: spacing.sm }}>
          <View style={{ gap: spacing.xs }}>
            <Text variant="headline">{`Set up ${name}`}</Text>
            {target ? <Text tone="secondary">{setupIntro(target)}</Text> : null}
          </View>

          {job && job.steps.length > 0 ? <SetupSteps job={job} /> : following ? <ActivityIndicator color={colors.accent} /> : null}

          {outcome ? (
            <Text
              tone={job?.state === "failed" ? "danger" : job?.state === "ready" ? "done" : "secondary"}
              accessibilityLiveRegion="polite"
            >
              {outcome}
            </Text>
          ) : null}
          {error ? (
            <Text tone="danger" accessibilityLiveRegion="polite">
              {error}
            </Text>
          ) : null}

          <View style={{ gap: spacing.sm }}>
            {job?.state === "ready" ? (
              <Button label="Done" onPress={close} block />
            ) : job?.state === "sign_in" && job.signInUrl ? (
              <Button
                label="Sign in"
                icon="log-in-outline"
                block
                onPress={() => inBackground(Linking.openURL(job.signInUrl ?? ""), "EngineSetup: sign in")}
              />
            ) : job?.state === "failed" || error ? (
              <Button label="Try again" icon="refresh-outline" block onPress={start} />
            ) : (
              <Button label="Set up automatically" block loading={started} onPress={start} />
            )}
            {target?.fallbackMachine && job?.state !== "ready" ? (
              <Button
                label={`Use ${target.fallbackLabel ?? "another device"} instead`}
                variant="secondary"
                block
                loading={moveRoom.isPending}
                onPress={switchDevice}
              />
            ) : null}
            {moveRoom.isError ? (
              <Text variant="footnote" tone="danger">
                {moveRoom.error.message}
              </Text>
            ) : null}
          </View>
        </ScrollView>
      </View>
    </Modal>
  );
}

/** Each step, with its mark: done, going now, to do, failed or skipped. */
function SetupSteps({ job }: { job: EngineSetupJob }) {
  const { colors, spacing } = useTheme();
  const tint = { done: colors.done, failed: colors.danger, skipped: colors.textTertiary, todo: colors.textTertiary, doing: colors.accent };
  return (
    <View style={{ gap: spacing.sm }} accessibilityRole="list">
      {job.steps.map((step) => {
        const icon = stepIcon(step.state);
        return (
          <View key={step.id} style={[styles.step, { gap: spacing.sm }]}>
            <View style={styles.mark}>
              {icon ? <Icon name={icon} size={18} color={tint[step.state]} /> : <ActivityIndicator size="small" color={colors.accent} />}
            </View>
            <View style={{ flex: 1, gap: 2 }}>
              <Text tone={step.state === "todo" || step.state === "skipped" ? "tertiary" : "primary"}>{step.title}</Text>
              {step.detail ? (
                <Text variant="footnote" tone={step.state === "failed" ? "danger" : "secondary"}>
                  {step.detail}
                </Text>
              ) : null}
            </View>
          </View>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  step: { flexDirection: "row", alignItems: "flex-start" },
  mark: { width: 22, alignItems: "center", paddingTop: 1 },
});
