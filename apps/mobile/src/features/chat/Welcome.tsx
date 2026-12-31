import { formatDeviceLiveness } from "@opensecond/client-sync/modelPicker";
import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Face, Icon, SuggestionChips, Text } from "@/ui";

const starters = ["What should I look at today?", "What did you do while I was away?", "Check on the build in an hour"];

export interface WelcomeProps {
  onStarter: (text: string) => void;
  /** Remembered project label shown in the 3-pill strip on new threads. */
  projectName?: string | null;
  onPickProject?: () => void;
  /** Remembered execution device label shown in the 3-pill strip. */
  deviceLabel?: string | null;
  deviceOnline?: boolean | null;
  deviceIsCloud?: boolean;
  deviceLastSeenLabel?: string | null;
  onPickDevice?: () => void;
  /** Whether the new thread runs in an isolated git worktree ("Own copy"). */
  worktree?: boolean;
  onToggleWorktree?: () => void;
}

/**
 * Empty thread / new chat screen: calm heading ("What should we work on?"),
 * optional remembered 3-pill target strip (project, device with liveness, "Own copy" worktree toggle),
 * and quick starter chips.
 */
export function Welcome({
  onStarter,
  projectName,
  onPickProject,
  deviceLabel,
  deviceOnline,
  deviceIsCloud = false,
  deviceLastSeenLabel,
  onPickDevice,
  worktree = false,
  onToggleWorktree,
}: WelcomeProps) {
  const { colors, radius, spacing } = useTheme();
  const tint = useEmberTint();

  const hasTargetPills =
    projectName !== undefined ||
    onPickProject !== undefined ||
    deviceLabel !== undefined ||
    deviceOnline !== undefined ||
    deviceIsCloud ||
    onPickDevice !== undefined ||
    worktree ||
    onToggleWorktree !== undefined;

  const resolvedProject = projectName?.trim() || "No project";
  const resolvedDevice = deviceLabel?.trim() || (deviceIsCloud ? "Cloud" : "This device");
  const livenessText = formatDeviceLiveness(deviceOnline, deviceLastSeenLabel, deviceIsCloud);
  const deviceDotColor =
    deviceIsCloud || deviceOnline === true ? colors.done : deviceOnline === false ? colors.textTertiary : colors.warning;

  return (
    <View style={[styles.center, { gap: spacing.lg, paddingVertical: spacing.xxl, paddingHorizontal: spacing.lg }]}>
      <Face size={88} tint={tint} />
      <View style={[styles.headingGroup, { gap: spacing.xs }]}>
        <Text variant="title" align="center" accessibilityRole="header">
          What should we work on?
        </Text>
        <Text variant="footnote" tone="secondary" align="center" style={styles.line}>
          Pick a project and device, or just start typing.
        </Text>
      </View>

      {hasTargetPills ? (
        <View style={[styles.pillsRow, { gap: spacing.xs }]} testID="welcome-target-pills">
          <Pressable
            testID="welcome-pill-project"
            onPress={
              onPickProject
                ? () => {
                    inBackground(Haptics.selectionAsync(), "Welcome: pickProject");
                    onPickProject();
                  }
                : undefined
            }
            disabled={!onPickProject}
            accessibilityRole="button"
            accessibilityLabel={`Project: ${resolvedProject}`}
            style={({ pressed }) => [
              styles.pill,
              {
                backgroundColor: colors.surfaceRaised,
                borderColor: colors.border,
                borderRadius: radius.pill,
                opacity: pressed && onPickProject ? 0.72 : 1,
              },
            ]}
          >
            <Icon name="folder-outline" size={14} color={colors.textSecondary} />
            <Text variant="footnote" weight="500" numberOfLines={1} style={styles.pillText}>
              {resolvedProject}
            </Text>
            {onPickProject ? <Icon name="chevron-down" size={12} color={colors.textTertiary} /> : null}
          </Pressable>

          <Pressable
            testID="welcome-pill-device"
            onPress={
              onPickDevice
                ? () => {
                    inBackground(Haptics.selectionAsync(), "Welcome: pickDevice");
                    onPickDevice();
                  }
                : undefined
            }
            disabled={!onPickDevice}
            accessibilityRole="button"
            accessibilityLabel={`Device: ${resolvedDevice}, ${livenessText}`}
            style={({ pressed }) => [
              styles.pill,
              {
                backgroundColor: colors.surfaceRaised,
                borderColor: colors.border,
                borderRadius: radius.pill,
                opacity: pressed && onPickDevice ? 0.72 : 1,
              },
            ]}
          >
            <View style={[styles.statusDot, { backgroundColor: deviceDotColor }]} />
            <Icon name={deviceIsCloud ? "cloud-outline" : "laptop-outline"} size={14} color={colors.textSecondary} />
            <Text variant="footnote" weight="500" numberOfLines={1} style={styles.pillText}>
              {resolvedDevice}
            </Text>
            {onPickDevice ? <Icon name="chevron-down" size={12} color={colors.textTertiary} /> : null}
          </Pressable>

          <Pressable
            testID="welcome-pill-worktree"
            onPress={
              onToggleWorktree
                ? () => {
                    inBackground(Haptics.selectionAsync(), "Welcome: toggleWorktree");
                    onToggleWorktree();
                  }
                : undefined
            }
            disabled={!onToggleWorktree}
            accessibilityRole="button"
            accessibilityState={{ selected: worktree }}
            accessibilityLabel={worktree ? "Own copy enabled" : "Own copy disabled"}
            style={({ pressed }) => [
              styles.pill,
              {
                backgroundColor: worktree ? `${colors.accent}18` : colors.surfaceRaised,
                borderColor: worktree ? colors.accent : colors.border,
                borderRadius: radius.pill,
                opacity: pressed && onToggleWorktree ? 0.72 : 1,
              },
            ]}
          >
            <Icon name="git-branch-outline" size={14} color={worktree ? colors.accent : colors.textSecondary} />
            <Text variant="footnote" weight={worktree ? "600" : "500"} tone={worktree ? "accent" : "primary"} numberOfLines={1}>
              Own copy
            </Text>
          </Pressable>
        </View>
      ) : null}

      <SuggestionChips suggestions={starters} onPick={onStarter} />
    </View>
  );
}

const styles = StyleSheet.create({
  center: { alignItems: "center" },
  headingGroup: { alignItems: "center" },
  line: { maxWidth: 300 },
  pillsRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", justifyContent: "center" },
  pill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    paddingHorizontal: 11,
    minHeight: 32,
    borderWidth: StyleSheet.hairlineWidth,
    maxWidth: 180,
  },
  pillText: { flexShrink: 1 },
  statusDot: { width: 6, height: 6, borderRadius: 3 },
});
