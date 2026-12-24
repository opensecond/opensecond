import { useState } from "react";
import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition, useReducedMotion } from "react-native-reanimated";
import type { LiveStep, MessageTrace, TraceSummary } from "@/api";
import { useMessageTrace } from "@/state/queries";
import { monoFont, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { stepMark } from "./liveSteps";
import { recapLabel } from "./agentSurfaces";
import { classifyDiffLine, traceLayout, traceSummaryLine } from "./trace";

const maxDiffLines = 60;
const maxOutputLines = 20;

/**
 * The turn's recap, folded by default: "Worked for 1m 4s ▾" (or "Worked through N steps" when the time is unknown).
 * Opening it fetches `GET /api/messages/{id}/trace` lazily and shows the steps.
 */
export function TraceRow({ messageId, summary, workedMs }: { messageId: number; summary: TraceSummary; workedMs?: number | null }) {
  const { colors, radius, spacing } = useTheme();
  const reduced = useReducedMotion();
  const [openForId, setOpenForId] = useState<number | null>(null);
  const open = openForId === messageId;
  const query = useMessageTrace(messageId, open);
  const label = recapLabel(workedMs, summary.steps);
  const detail = traceSummaryLine(summary);

  return (
    <Animated.View layout={reduced ? undefined : LinearTransition.duration(160)} style={[traceLayout.root, { gap: spacing.xs }]}>
      <Pressable
        onPress={() => setOpenForId((was) => (was === messageId ? null : messageId))}
        hitSlop={6}
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={`${label}, ${detail}, ${open ? "hide the steps" : "show the steps"}`}
        style={({ pressed }) => [
          traceLayout.toggle,
          {
            gap: 4,
            paddingHorizontal: spacing.xs,
            paddingVertical: 2,
            borderRadius: radius.sm,
            opacity: pressed ? 0.6 : 1,
          },
        ]}
      >
        <Text variant="chat" tone="secondary" numberOfLines={1} style={traceLayout.wrapText}>
          {label}
        </Text>
        <Icon name={open ? "chevron-up" : "chevron-down"} size={14} color={colors.textSecondary} />
      </Pressable>

      {open ? (
        <Animated.View
          entering={reduced ? undefined : FadeIn.duration(160)}
          exiting={reduced ? undefined : FadeOut.duration(120)}
          style={[
            traceLayout.card,
            {
              backgroundColor: colors.surface,
              borderColor: colors.border,
              borderWidth: StyleSheet.hairlineWidth,
              borderRadius: radius.md,
              padding: spacing.sm + 2,
              gap: spacing.sm,
            },
          ]}
        >
          <Text variant="footnote" tone="tertiary" style={traceLayout.wrapText}>
            {detail}
          </Text>
          {query.data ? (
            <TraceDetailBody trace={query.data} />
          ) : query.isError ? (
            <Text variant="footnote" tone="danger" style={traceLayout.wrapText}>
              {query.error.message}
            </Text>
          ) : (
            <ActivityIndicator size="small" color={colors.accent} />
          )}
        </Animated.View>
      ) : null}
    </Animated.View>
  );
}

function TraceDetailBody({ trace }: { trace: MessageTrace }) {
  const { spacing } = useTheme();
  return (
    <View style={[traceLayout.body, { gap: spacing.sm }]}>
      {trace.steps.map((step) => (
        <TraceStepItem key={step.id} step={step} />
      ))}
      {trace.cut ? (
        <Text variant="caption" tone="tertiary" style={traceLayout.wrapText}>
          {trace.session
            ? `Some details were trimmed to fit. Full transcript stays on the device (${trace.session}).`
            : "Some details were trimmed to fit."}
        </Text>
      ) : null}
    </View>
  );
}

function TraceStepItem({ step }: { step: LiveStep }) {
  const { colors, radius, spacing } = useTheme();
  const mark = stepMark(step);
  const detail = step.detail;
  const diffLines = detail?.diff ? detail.diff.split("\n").slice(0, maxDiffLines) : [];
  const outputLines = detail?.output ? detail.output.split("\n").slice(0, maxOutputLines).join("\n") : "";

  return (
    <View style={[traceLayout.step, { gap: 4 }]}>
      <View style={[traceLayout.stepHeader, { gap: 6 }]}>
        <View style={styles.mark}>
          {mark === "done" ? (
            <Icon name="checkmark" size={12} color={colors.done} />
          ) : mark === "failed" ? (
            <Text variant="caption" tone="danger" weight="600">
              !
            </Text>
          ) : (
            <View style={[styles.dot, { backgroundColor: colors.accent }]} />
          )}
        </View>
        <Text variant="footnote" weight="600" style={traceLayout.wrapText}>
          {step.label}
        </Text>
      </View>

      {detail ? (
        <View style={[traceLayout.detail, { gap: 4 }]}>
          {detail.command ? (
            <View style={[traceLayout.commandRow, { gap: 6 }]}>
              <View
                style={[
                  traceLayout.commandBox,
                  {
                    backgroundColor: colors.surfaceRaised,
                    paddingHorizontal: 6,
                    paddingVertical: 2,
                    borderRadius: radius.sm,
                  },
                ]}
              >
                <Text variant="caption" tone="secondary" style={[styles.mono, traceLayout.wrapText]}>
                  $ {detail.command}
                </Text>
              </View>
              {detail.exit !== null && detail.exit !== undefined ? (
                <View
                  style={[
                    traceLayout.exitBadge,
                    {
                      borderColor: detail.exit === 0 ? colors.done : colors.danger,
                      borderWidth: 1,
                      borderRadius: radius.sm,
                      paddingHorizontal: 5,
                      paddingVertical: 1,
                    },
                  ]}
                >
                  <Text
                    variant="caption"
                    style={{
                      color: detail.exit === 0 ? colors.done : colors.danger,
                    }}
                  >
                    exit {detail.exit}
                  </Text>
                </View>
              ) : null}
            </View>
          ) : null}

          {detail.files?.map((file) => {
            const added = file.added ?? 0;
            const removed = file.removed ?? 0;
            const suffix = file.edited && (added > 0 || removed > 0) ? `(+${added} \u2212${removed})` : file.edited ? "(edited)" : "(read)";
            return (
              <View key={file.path} style={[traceLayout.fileRow, { gap: 4 }]}>
                <Text
                  variant="caption"
                  tone="secondary"
                  numberOfLines={1}
                  ellipsizeMode="middle"
                  style={[styles.mono, traceLayout.filePath]}
                >
                  {file.path}
                </Text>
                <Text variant="caption" tone="tertiary" style={traceLayout.fileStats}>
                  {suffix}
                </Text>
              </View>
            );
          })}

          {diffLines.length > 0 ? (
            <View
              style={[traceLayout.codeBlock, { backgroundColor: colors.surfaceRaised, borderRadius: radius.sm, padding: spacing.xs + 2 }]}
            >
              {diffLines.map((line, ix) => {
                const kind = classifyDiffLine(line);
                const color =
                  kind === "add" ? colors.done : kind === "remove" ? colors.danger : kind === "meta" ? colors.info : colors.textSecondary;
                return (
                  <Text key={ix} variant="caption" style={[styles.mono, traceLayout.wrapText, { color }]}>
                    {line}
                  </Text>
                );
              })}
            </View>
          ) : null}

          {outputLines.trim() !== "" ? (
            <View
              style={[traceLayout.codeBlock, { backgroundColor: colors.surfaceRaised, borderRadius: radius.sm, padding: spacing.xs + 2 }]}
            >
              <Text variant="caption" tone="secondary" style={[styles.mono, traceLayout.wrapText]}>
                {outputLines}
              </Text>
            </View>
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  mark: { width: 12, paddingTop: 2, alignItems: "center" },
  dot: { width: 6, height: 6, borderRadius: 3 },
  mono: { fontFamily: monoFont },
});
