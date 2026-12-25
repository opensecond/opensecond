import * as Clipboard from "expo-clipboard";
import { memo, useMemo, useState, type ReactNode } from "react";
import { Linking, Text as NativeText, Pressable, ScrollView, StyleSheet, View, type TextStyle } from "react-native";
import { inBackground } from "@/log";
import { monoFont, useTheme, type TypeVariant } from "@/theme";
import { formatInlineMathText } from "./latexAst";
import { getCachedBlocks, getCachedInline, isRightToLeft, type Block, type Span } from "./markdownParse";
import { InlineMath, MathBlock } from "./MathView";
import { mentionTagColor, type MentionMeta } from "./AgentMentionChip";
import { castRoleFor } from "./cast";
import { Text } from "./Text";

export interface MarkdownProps {
  text: string;
  /** Optional stable cache key (for example `<messageId>:<updatedAt>`) for the bounded AST cache. */
  cacheKey?: string;
  /** Optional pre-parsed blocks so callers checking block structure avoid parsing twice. */
  blocks?: readonly Block[];
  variant?: TypeVariant;
  /** The words' color (your own bubble's text); the theme's text by default. */
  color?: string;
  /** Two sentences a paragraph (OpenSecond's answers in the chat). */
  split?: boolean;
  /** A paragraph's lines stay on their own lines, as typed (your own messages). */
  breaks?: boolean;
  /** A task key (`taskKey(123)`) is a link to its task. */
  taskRefs?: boolean;
  /** Rich mention metadata (cast role, presence, DM target) keyed by handle/name. */
  mentions?: readonly MentionMeta[];
  /** Called when a user taps an inline rendered mention chip. */
  onMentionPress?: (meta: MentionMeta) => void;
  /** Bumps mention chip tint mix by +4% so chips stay crisp on warm user-sent bubbles. */
  onUserBubble?: boolean;
  /** A tapped link; the system opens it by default. */
  onLink?: (url: string) => void;
  /** A picture on its own line (![alt](url)); left out when not given. */
  image?: (url: string, alt: string) => ReactNode;
  selectable?: boolean;
}

/** Markdown as the chat shows it: blocks with air between them, quotes with their own Copy, tables as small cards. */
export const Markdown = memo(function Markdown({
  text,
  cacheKey,
  blocks: preParsedBlocks,
  variant = "body",
  color,
  split = false,
  breaks = false,
  taskRefs = false,
  mentions,
  onMentionPress,
  onUserBubble = false,
  onLink = (url) => inBackground(Linking.openURL(url), "Markdown: openURL"),
  image,
  selectable = false,
}: MarkdownProps) {
  const theme = useTheme();
  const hasMentionsProp = mentions !== undefined;
  const mentionNamesKey =
    mentions
      ?.flatMap((m) => [m.name, m.handle, m.role !== "human" && m.id && !m.id.includes("@") ? m.id : ""])
      .filter(Boolean)
      .join("\u0000") ?? "";
  const mentionNames = useMemo(
    () => (hasMentionsProp ? (mentionNamesKey ? mentionNamesKey.split("\u0000") : []) : undefined),
    [hasMentionsProp, mentionNamesKey],
  );
  const blocks = useMemo(
    () => preParsedBlocks ?? getCachedBlocks(text, cacheKey, { split, breaks }),
    [preParsedBlocks, text, cacheKey, split, breaks],
  );
  const ink = color ?? theme.colors.text;
  // On your own bubble links keep the bubble's ink, underlined; elsewhere the accent.
  const linkColor = color ?? theme.colors.accent;
  const inline = (s: string, style?: TextStyle) => (
    <Inline
      text={s}
      taskRefs={taskRefs}
      mentions={mentions}
      onMentionPress={onMentionPress}
      onUserBubble={onUserBubble}
      color={ink}
      linkColor={linkColor}
      variant={variant}
      onLink={onLink}
      selectable={selectable}
      style={style}
    />
  );
  return (
    <View style={{ gap: theme.spacing.sm }}>
      {blocks.map((block, i) => (
        <BlockView
          key={i}
          block={block}
          inline={inline}
          color={ink}
          variant={variant}
          image={image}
          taskRefs={taskRefs}
          mentionNames={mentionNames}
        />
      ))}
    </View>
  );
});

/**
 * A heading in the chat voice steps above its 14.5/22 prose: 19/26 bold (#), 16/22 semibold (##), then 14.5/22
 * semibold. Elsewhere a heading is its variant's size in semibold.
 */
export function headingStyle(variant: TypeVariant, level: number): TextStyle {
  if (variant !== "chat") return { fontWeight: "600" };
  if (level <= 1) return { fontWeight: "700", fontSize: 19, lineHeight: 26, letterSpacing: -0.38 };
  if (level === 2) return { fontWeight: "600", fontSize: 16, lineHeight: 22, letterSpacing: -0.2 };
  return { fontWeight: "600", fontSize: 14.5, lineHeight: 22, letterSpacing: -0.1 };
}

export function BlockView({
  block,
  inline,
  color,
  variant,
  image,
  taskRefs = false,
  mentionNames,
}: {
  block: Block;
  inline: (text: string, style?: TextStyle) => ReactNode;
  color: string;
  variant: TypeVariant;
  image?: (url: string, alt: string) => ReactNode;
  taskRefs?: boolean;
  mentionNames?: readonly string[];
}) {
  const { colors, radius, spacing, type } = useTheme();
  const dir = (s: string) => direction(s, taskRefs, mentionNames);
  switch (block.kind) {
    case "para":
      return inline(block.text, dir(block.text));
    case "heading":
      return inline(block.text, { ...headingStyle(variant, block.level), ...dir(block.text) });
    case "item":
      return (
        <View style={[styles.row, { gap: spacing.sm, paddingLeft: block.depth * 18 }]}>
          <Text variant={variant} weight="600" style={[styles.marker, { color: colors.textSecondary }]}>
            {block.marker}
          </Text>
          <View style={styles.fill}>{inline(block.text, dir(block.text))}</View>
        </View>
      );
    case "quote":
      return <Quote text={block.text} inline={inline} taskRefs={taskRefs} mentionNames={mentionNames} />;
    case "code":
      return (
        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          style={{ backgroundColor: colors.surfaceRaised, borderRadius: radius.sm }}
        >
          <Text selectable style={[type.footnote, styles.mono, { color, padding: spacing.md }]}>
            {block.text}
          </Text>
        </ScrollView>
      );
    case "math":
      return <MathBlock latex={block.text} color={color} variant={variant} />;
    case "table":
      return <Table rows={block.rows} inline={inline} />;
    case "image":
      return image ? <>{image(block.url, block.alt)}</> : null;
    case "rule":
      return <View style={{ height: StyleSheet.hairlineWidth, backgroundColor: colors.border }} />;
  }
}

// A quote is a draft you may send as your own: its own Copy, the words only.
function Quote({
  text,
  inline,
  taskRefs = false,
  mentionNames,
}: {
  text: string;
  inline: (text: string, style?: TextStyle) => ReactNode;
  taskRefs?: boolean;
  mentionNames?: readonly string[];
}) {
  const { colors, spacing } = useTheme();
  const [copiedForText, setCopiedForText] = useState<string | null>(null);
  const copied = copiedForText === text;
  const copy = () => {
    inBackground(Clipboard.setStringAsync(text), "Markdown: setStringAsync");
    setCopiedForText(text);
    setTimeout(() => setCopiedForText((cur) => (cur === text ? null : cur)), 2_000);
  };
  return (
    <View style={{ gap: spacing.xs, paddingLeft: spacing.md, borderLeftWidth: 3, borderLeftColor: colors.border }}>
      {inline(text, { color: colors.textSecondary, ...direction(text, taskRefs, mentionNames) })}
      <Pressable onPress={copy} accessibilityRole="button" accessibilityLabel="Copy the quote" hitSlop={8} style={styles.copy}>
        <Text variant="footnote" tone="accent" weight="600">
          {copied ? "Copied" : "Copy"}
        </Text>
      </Pressable>
    </View>
  );
}

// Each row a small card: its first cell the title, then "column: value" lines. It reads on a phone at any width.
function Table({ rows, inline }: { rows: string[][]; inline: (text: string, style?: TextStyle) => ReactNode }) {
  const { colors, spacing } = useTheme();
  const head = rows.length > 1 ? rows[0]! : [];
  const body = rows.length > 1 ? rows.slice(1) : rows;
  return (
    <View style={{ gap: spacing.sm }}>
      {body.map((row, r) => (
        <View
          key={r}
          style={{
            gap: 2,
            paddingTop: r > 0 ? spacing.sm : 0,
            borderTopWidth: r > 0 ? StyleSheet.hairlineWidth : 0,
            borderColor: colors.border,
          }}
        >
          {row[0] ? inline(row[0], { fontWeight: "600" }) : null}
          {row.slice(1).map((cell, c) => {
            if (cell === "") return null;
            const label = head[c + 1]
              ? getCachedInline(head[c + 1]!)
                  .map((s) => (s.math ? formatInlineMathText(s.text) : s.text))
                  .join("")
              : "";
            return <View key={c}>{inline(label ? `${label}: ${cell}` : cell)}</View>;
          })}
        </View>
      ))}
    </View>
  );
}

export interface InlineProps {
  text: string;
  taskRefs: boolean;
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  onUserBubble?: boolean;
  color: string;
  linkColor: string;
  variant: TypeVariant;
  onLink: (url: string) => void;
  selectable: boolean;
  style?: TextStyle;
}

export function Inline({
  text,
  taskRefs,
  mentions,
  onMentionPress,
  onUserBubble = false,
  color,
  linkColor,
  variant,
  onLink,
  selectable,
  style,
}: InlineProps) {
  const theme = useTheme();
  const scheme: "light" | "dark" = theme.scheme === "dark" ? "dark" : "light";
  const hasMentionsProp = mentions !== undefined;
  const mentionNamesKey =
    mentions
      ?.flatMap((m) => [m.name, m.handle, m.role !== "human" && m.id && !m.id.includes("@") ? m.id : ""])
      .filter(Boolean)
      .join("\u0000") ?? "";
  const mentionNames = useMemo(
    () => (hasMentionsProp ? (mentionNamesKey ? mentionNamesKey.split("\u0000") : []) : undefined),
    [hasMentionsProp, mentionNamesKey],
  );
  const spans = useMemo(() => getCachedInline(text, undefined, { taskRefs, mentionNames }), [text, taskRefs, mentionNames]);
  const hasRtl = /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/.test(text);
  const hasDisplayMath = spans.some((s) => s.math && s.display);
  const renderSpan = (span: Span, i: number) => (
    <SpanText
      key={i}
      span={span}
      codeFill={theme.colors.surfaceRaised}
      linkColor={linkColor}
      onLink={onLink}
      mentions={mentions}
      onMentionPress={onMentionPress}
      onUserBubble={onUserBubble}
      scheme={scheme}
      hasRtl={hasRtl}
    />
  );
  if (hasDisplayMath) {
    const parts: ReactNode[] = [];
    let inlineBuf: Span[] = [];
    let partIdx = 0;

    const flushInline = () => {
      const buf = inlineBuf;
      inlineBuf = [];
      if (buf.every((s) => !s.math && s.text.trim() === "")) return;
      parts.push(
        <Text key={`in-${partIdx}`} variant={variant} selectable={selectable} style={[{ color }, style]}>
          {buf.map(renderSpan)}
        </Text>,
      );
      partIdx += 1;
    };

    for (const span of spans) {
      if (span.math && span.display) {
        flushInline();
        parts.push(<MathBlock key={`dm-${partIdx}`} latex={span.text} color={color} variant={variant} />);
        partIdx += 1;
      } else {
        inlineBuf.push(span);
      }
    }
    flushInline();
    return <View style={{ gap: theme.spacing.xs }}>{parts}</View>;
  }

  return (
    <Text variant={variant} selectable={selectable} style={[{ color }, style]}>
      {spans.map(renderSpan)}
    </Text>
  );
}

function normalizeMentionKey(raw: string): string {
  return raw
    .replace(/[\u2068\u2069]/g, "")
    .trim()
    .replace(/^@/, "")
    .replace(/[ \u00A0-]+/g, " ")
    .toLowerCase();
}

function resolveMentionMeta(raw: string, mentions: readonly MentionMeta[] | undefined): MentionMeta {
  const clean = raw
    .replace(/[\u2068\u2069]/g, "")
    .trim()
    .replace(/^@/, "");
  const key = normalizeMentionKey(raw);
  const match = mentions?.find(
    (m) => normalizeMentionKey(m.name) === key || normalizeMentionKey(m.handle) === key || m.id?.toLowerCase() === key,
  );
  if (match) return match;
  return {
    handle: clean,
    name: clean.replace(/[ \u00A0-]+/g, " "),
    role: castRoleFor({ id: clean, name: clean }),
  };
}

// Nested in the paragraph's Text, so it inherits its size and color and only adds its own marks.
function SpanText({
  span,
  codeFill,
  linkColor,
  onLink,
  mentions,
  onMentionPress,
  scheme,
  hasRtl,
}: {
  span: Span;
  codeFill: string;
  linkColor: string;
  onLink: (url: string) => void;
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  onUserBubble?: boolean;
  scheme: "light" | "dark";
  hasRtl: boolean;
}) {
  if (span.mention) {
    const meta = resolveMentionMeta(span.text, mentions);
    const displayName = meta.name.trim().replace(/^@/, "");
    const renderedBody = `@${displayName.length < 25 ? displayName.replace(/ /g, "\u00A0") : displayName}`;
    const label = hasRtl ? `\u2068${renderedBody}\u2069` : renderedBody;
    return (
      <NativeText
        testID="mention-tag"
        onPress={onMentionPress ? () => onMentionPress(meta) : undefined}
        accessibilityRole={onMentionPress ? "button" : undefined}
        accessibilityLabel={onMentionPress ? `${displayName}. Opens agent info` : `@${displayName}`}
        style={{ color: mentionTagColor(meta.role, scheme) }}
      >
        {label}
      </NativeText>
    );
  }
  const style: TextStyle = {
    ...(span.bold ? { fontWeight: "700" } : {}),
    ...(span.italic ? { fontStyle: "italic" } : {}),
    ...(span.code ? { fontFamily: monoFont, backgroundColor: codeFill } : {}),
    ...(span.link ? { color: linkColor, textDecorationLine: "underline" } : {}),
  };
  if (span.math) {
    return <InlineMath latex={span.text} style={style} />;
  }
  const link = span.link;
  if (!link) return <NativeText style={style}>{span.text}</NativeText>;
  return (
    <NativeText style={style} onPress={() => onLink(link)} accessibilityRole="link">
      {span.text}
    </NativeText>
  );
}

function direction(text: string, taskRefs = false, mentionNames?: readonly string[]): TextStyle {
  const bare = taskRefs
    ? getCachedInline(text, undefined, { taskRefs, mentionNames })
        .filter((s) => !s.mention)
        .map((s) => s.text)
        .join("")
    : text;
  return isRightToLeft(bare) ? { writingDirection: "rtl", textAlign: "right" } : {};
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "flex-start" },
  marker: { minWidth: 18, textAlign: "right" },
  fill: { flex: 1 },
  mono: { fontFamily: monoFont },
  copy: { alignSelf: "flex-start" },
});
