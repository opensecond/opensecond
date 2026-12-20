import { useState } from "react";
import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import { callInput, detailText } from "@opensecond/tool-lines";
import { ASSISTANT, OWNER, type SessionStep } from "@/api";
import { Attachments } from "@/features/chat/Attachments";
import { chatCardSurface, chatInk } from "@/features/chat/chatCard";
import { monoFont, useTheme } from "@/theme";
import { Collapsible, Icon, Text, type IconName } from "@/ui";
import { CodeBlock, DiffBlock, LongText } from "./Blocks";
import { brief, foldedLabel, insideItems, toolLine, whoSaid, type ToolCall } from "./transcript";

/** A message to it (yours, OpenSecond's, the runner's) in a tinted box, or Claude's words. */
export function SaidView({ step, queued, onLink }: { step: SessionStep; queued: boolean; onLink: (url: string) => void }) {
  const { colors, radius, spacing } = useTheme();
  if (step.kind !== "user") return <LongText text={step.text ?? ""} onLink={onLink} />;
  const words = brief(step.text ?? "");
  const files = step.files ?? [];
  const showWords = words.trim() !== "" && !(files.length > 0 && words === "(see the files)");
  const mine = step.by === OWNER;
  return (
    <View style={{ gap: spacing.xs, padding: spacing.sm + 2, borderRadius: radius.md, backgroundColor: colors.surfaceRaised }}>
      <View style={[styles.row, { gap: spacing.sm }]}>
        <Text
          variant="caption"
          weight="600"
          style={{ color: mine ? colors.accent : step.by === ASSISTANT ? colors.working : colors.textSecondary }}
        >
          {whoSaid(step.by)}
        </Text>
        {queued && (
          <View style={[styles.row, { gap: 3 }]}>
            <Icon name="time-outline" size={12} color={colors.textSecondary} />
            <Text variant="caption" tone="secondary">
              Queued
            </Text>
          </View>
        )}
      </View>
      {showWords && <Collapsible text={words} variant="callout" />}
      {files.length > 0 && <Attachments files={files} />}
    </View>
  );
}

/** A turn's end ("Turn 3 · done"), or what happened to the session (moved account, restarted). */
export function NoteView({ step }: { step: SessionStep }) {
  const { colors, spacing } = useTheme();
  if (step.kind === "end") {
    return (
      <Text variant="caption" tone="tertiary">
        Turn {step.n ?? 0} · {step.outcome === "completed" ? "done" : (step.outcome ?? "")}
      </Text>
    );
  }
  const text = step.text ?? "";
  return (
    <View style={[styles.row, { gap: spacing.xs }]}>
      <Icon name={text.startsWith("Moved") ? "swap-horizontal" : "information-circle-outline"} size={14} color={colors.warning} />
      <Text variant="footnote" tone="warning" style={styles.fill}>
        {text}
      </Text>
    </View>
  );
}

const toolIcons: Record<string, IconName> = {
  Bash: "terminal-outline",
  Read: "document-text-outline",
  Edit: "pencil",
  Write: "pencil",
  MultiEdit: "pencil",
  NotebookEdit: "pencil",
  Grep: "search",
  Glob: "search",
  Agent: "people-outline",
  Task: "people-outline",
  WebSearch: "globe-outline",
  WebFetch: "globe-outline",
};

/**
 * One call as the frames' tool line: its glyph, what it did in monospace, a spinner while it runs; open, its input or
 * diff, what it returned, and a helper agent's own steps. `first` leaves off the hairline a card puts between lines.
 */
export function ToolLine({
  tool,
  live,
  onLink,
  first = true,
}: {
  tool: ToolCall;
  live: boolean;
  onLink: (url: string) => void;
  first?: boolean;
}) {
  const theme = useTheme();
  const { colors, spacing } = theme;
  const ink = chatInk(theme);
  const [open, setOpen] = useState(false);
  const c = tool.call;
  if (c.kind === "thinking") return <ThoughtLine step={c} />;
  const failed = tool.result?.error === true;
  const helperCalls = tool.inside.filter((s) => s.kind === "tool").length;
  const line = toolLine(c);
  return (
    <View style={[{ gap: spacing.xs + 2 }, !first && { borderTopWidth: 1, borderTopColor: ink.line }]}>
      <Pressable
        onPress={() => setOpen((o) => !o)}
        accessibilityRole="button"
        accessibilityLabel={`${line}${failed ? ", failed" : ""}`}
        accessibilityHint={open ? "Hides details" : "Shows details"}
        accessibilityState={{ expanded: open }}
        style={[styles.row, styles.toolLine]}
      >
        <Icon name={toolIcons[c.name ?? ""] ?? "construct-outline"} size={17} color={colors.textTertiary} />
        <Text numberOfLines={open ? 4 : 1} style={[styles.fill, styles.mono, { color: failed ? colors.danger : colors.text }]}>
          {line}
        </Text>
        {tool.result === null && live ? (
          <ActivityIndicator size="small" color={colors.accent} />
        ) : failed ? (
          <Icon name="close-circle" size={14} color={colors.danger} />
        ) : null}
        {helperCalls > 0 && (
          <Text variant="caption" tone="secondary">
            {helperCalls}
          </Text>
        )}
        <Icon name={open ? "chevron-up" : "chevron-down"} size={12} color={colors.textTertiary} />
      </Pressable>
      {open && (
        <View style={{ gap: spacing.xs + 2, paddingBottom: spacing.sm }}>
          {c.diff ? <DiffBlock text={c.diff} /> : callInput(c) ? <CodeBlock title="Input" text={detailText(callInput(c))} /> : null}
          {tool.result?.text ? <CodeBlock title={failed ? "Error" : "Output"} text={detailText(tool.result.text)} error={failed} /> : null}
          {tool.inside.length > 0 && <HelperSteps tool={tool} live={live} onLink={onLink} />}
        </View>
      )}
    </View>
  );
}

function HelperSteps({ tool, live, onLink }: { tool: ToolCall; live: boolean; onLink: (url: string) => void }) {
  const { colors, spacing } = useTheme();
  return (
    <View style={{ gap: spacing.xs, paddingLeft: spacing.md, borderLeftWidth: 2, borderLeftColor: colors.border }}>
      <Text variant="caption" tone="secondary" weight="600">
        {"Helper agent's steps"}
      </Text>
      {insideItems(tool).map((item, i) => {
        switch (item.kind) {
          case "said":
            return (
              <Text key={i} variant="caption" numberOfLines={8} selectable>
                {item.step.text ?? ""}
              </Text>
            );
          case "tools":
            return item.calls.map((call) => <ToolLine key={call.call.seq} tool={call} live={live} onLink={onLink} />);
          case "note":
            return <NoteView key={i} step={item.step} />;
          default:
            return null;
        }
      })}
    </View>
  );
}

/** A finished thinking block: "Thought for 6s"; open, what it thought, when it shared it. */
function ThoughtLine({ step }: { step: SessionStep }) {
  const { colors, spacing } = useTheme();
  const [open, setOpen] = useState(false);
  const has = (step.text ?? "").trim() !== "";
  const label = step.ms === undefined ? "Thought" : `Thought for ${Math.max(1, Math.round(step.ms / 1000))}s`;
  return (
    <View style={{ gap: spacing.xs }}>
      <Pressable
        onPress={has ? () => setOpen((o) => !o) : undefined}
        accessibilityRole={has ? "button" : undefined}
        accessibilityLabel={label}
        style={[styles.row, { gap: spacing.sm, minHeight: 28 }]}
      >
        <Icon name="bulb-outline" size={14} color={colors.textSecondary} />
        <Text variant="caption" tone="secondary" style={[styles.fill, styles.italic]}>
          {label}
        </Text>
        {has && <Icon name={open ? "chevron-up" : "chevron-down"} size={12} color={colors.textTertiary} />}
      </Pressable>
      {open && (
        <Text variant="caption" tone="secondary" selectable style={[styles.italic, { paddingLeft: spacing.xl }]}>
          {step.text}
        </Text>
      )}
    </View>
  );
}

/** A finished run of calls as the frames' fold line: "› 12 steps · ran the tests · 1 failed"; open, its lines on a card. */
export function FoldedTools({ calls, onLink }: { calls: ToolCall[]; onLink: (url: string) => void }) {
  const theme = useTheme();
  const { colors, spacing } = theme;
  const [open, setOpen] = useState(false);
  const { label, last, failed } = foldedLabel(calls);
  return (
    <View style={{ gap: spacing.xs }}>
      <Pressable
        onPress={() => setOpen((o) => !o)}
        accessibilityRole="button"
        accessibilityLabel={[label, last, failed > 0 ? `${failed} failed` : null].filter(Boolean).join(", ")}
        accessibilityState={{ expanded: open }}
        style={[styles.row, { gap: 5, minHeight: 32, paddingHorizontal: 4 }]}
      >
        <Icon name={open ? "chevron-down" : "chevron-forward"} size={14} color={colors.textTertiary} weight="bold" />
        <Text style={[styles.fold, { color: colors.textTertiary }]}>{label}</Text>
        {last && (
          <Text numberOfLines={1} style={[styles.fold, styles.shrink, { color: colors.textTertiary }]}>
            · {last}
          </Text>
        )}
        {failed > 0 && <Text style={[styles.fold, { color: colors.danger }]}>· {failed} failed</Text>}
      </Pressable>
      {open && (
        <View style={[chatCardSurface(theme, 20), styles.card]}>
          {calls.map((call, i) => (
            <ToolLine key={call.call.seq} tool={call} live={false} onLink={onLink} first={i === 0} />
          ))}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
  italic: { fontStyle: "italic" },
  // The frames' tool line: 47 high, a 17pt glyph, 13.5 monospace.
  toolLine: { gap: 11, minHeight: 47 },
  mono: { fontFamily: monoFont, fontSize: 13.5, lineHeight: 18, letterSpacing: -0.27 },
  fold: { fontSize: 14.5, lineHeight: 19 },
  card: { paddingHorizontal: 16 },
});
