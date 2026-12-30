import {
  MAX_EXTENSION_VIEW_DEPTH,
  type DeclarativeViewProvider,
  type ExtensionViewAction,
  type ExtensionViewActionEvent,
  type ExtensionViewActionRowNode,
  type ExtensionViewDocument,
  type ExtensionViewFieldNode,
  type ExtensionViewKpiGridNode,
  type ExtensionViewListRowNode,
  type ExtensionViewMetricRowNode,
  type ExtensionViewNode,
  type ExtensionViewNoticeNode,
  type ExtensionViewSectionNode,
  type ExtensionViewToggleRowNode,
  type ExtensionViewTone,
} from "@opensecond/client-kernel/ui";
import { useCallback, useMemo, useState, useSyncExternalStore } from "react";
import { Pressable, StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import { inBackground, logError } from "@/log";
import { useTheme, type Palette } from "@/theme";
import { Button, type ButtonVariant } from "@/ui/Button";
import { Chip, type ChipTone } from "@/ui/Chip";
import { Icon, ICON_MAP, type IconName } from "@/ui/Icon";
import { ListRow } from "@/ui/ListRow";
import { Section } from "@/ui/Section";
import { Text, type TextTone } from "@/ui/Text";
import { TextField } from "@/ui/TextField";
import { Toggle } from "@/ui/Toggle";

export interface DeclarativeExtensionViewProps {
  readonly provider?: DeclarativeViewProvider;
  readonly document?: ExtensionViewDocument;
  readonly onAction?: (event: ExtensionViewActionEvent) => void | Promise<void>;
  readonly style?: StyleProp<ViewStyle>;
  readonly testID?: string;
}

const noopSubscribe = (): (() => void) => () => undefined;
const zeroSnapshot = (): number => 0;

const ICON_ALIASES: Readonly<Record<string, IconName>> = {
  bolt: "flash-outline",
  warning: "warning-outline",
  warn: "warning-outline",
  check: "checkmark-circle-outline",
  success: "checkmark-circle-outline",
  info: "information-circle-outline",
  error: "alert-circle-outline",
  danger: "alert-circle-outline",
};

function resolveOptionalIcon(name: string | undefined): IconName | undefined {
  if (typeof name !== "string") return undefined;
  const trimmed = name.trim();
  if (trimmed === "") return undefined;
  if (Object.prototype.hasOwnProperty.call(ICON_MAP, trimmed)) return trimmed as IconName;
  return Object.prototype.hasOwnProperty.call(ICON_ALIASES, trimmed) ? ICON_ALIASES[trimmed] : undefined;
}

function mapActionVariant(variant: ExtensionViewAction["variant"]): ButtonVariant {
  if (variant === "primary") return "primary";
  if (variant === "ghost") return "plain";
  return "secondary";
}

function mapValueTone(tone: ExtensionViewTone | undefined): TextTone {
  if (tone === "success") return "done";
  if (tone === "warn") return "warning";
  if (tone === "danger") return "danger";
  return "primary";
}

function mapChipTone(tone: ExtensionViewTone | undefined): ChipTone {
  if (tone === "success") return "done";
  if (tone === "warn") return "warning";
  if (tone === "danger") return "danger";
  return "muted";
}

function noticePalette(tone: ExtensionViewTone, colors: Palette): { bg: string; border: string; ink: string; icon: IconName } {
  switch (tone) {
    case "success":
      return {
        bg: colors.statusSuccessBg,
        border: colors.statusSuccess,
        ink: colors.statusSuccessText,
        icon: "checkmark-circle-outline",
      };
    case "warn":
      return {
        bg: colors.statusWarningBg,
        border: colors.statusWarning,
        ink: colors.statusWarningText,
        icon: "warning-outline",
      };
    case "danger":
      return {
        bg: colors.statusErrorBg,
        border: colors.statusError,
        ink: colors.statusErrorText,
        icon: "alert-circle-outline",
      };
    case "neutral":
    default:
      return {
        bg: colors.surfaceRaised,
        border: colors.borderDefault,
        ink: colors.text,
        icon: "information-circle-outline",
      };
  }
}

function useProviderDocument(provider: DeclarativeViewProvider | undefined): ExtensionViewDocument | null {
  const binding = useMemo(() => {
    if (!provider) return null;
    let version = 0;
    return {
      subscribe: (listener: () => void) =>
        provider.subscribe(() => {
          version += 1;
          listener();
        }),
      getSnapshot: () => version,
    };
  }, [provider]);

  const version = useSyncExternalStore(
    binding ? binding.subscribe : noopSubscribe,
    binding ? binding.getSnapshot : zeroSnapshot,
    binding ? binding.getSnapshot : zeroSnapshot,
  );

  return useMemo(() => (provider && version >= 0 ? provider.getDocument() : null), [provider, version]);
}

function invokeHandler(
  handler: ((event: ExtensionViewActionEvent) => void | Promise<void>) | undefined,
  event: ExtensionViewActionEvent,
  label: string,
): void {
  if (!handler) return;
  try {
    const result = handler(event);
    if (result instanceof Promise) {
      inBackground(result, label);
    }
  } catch (cause) {
    logError(label, cause);
  }
}

interface NodeRendererProps {
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
  readonly depth: number;
}

function ActionButton({
  action,
  dispatch,
  testID,
}: {
  readonly action: ExtensionViewAction;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
  readonly testID?: string;
}) {
  const inactive = Boolean(action.disabled) || Boolean(action.loading);
  return (
    <View testID={testID}>
      <Button
        label={action.label}
        variant={mapActionVariant(action.variant)}
        disabled={Boolean(action.disabled)}
        loading={Boolean(action.loading)}
        onPress={() => {
          if (inactive) return;
          dispatch({ actionId: action.id });
        }}
      />
    </View>
  );
}

function SectionNodeView({
  node,
  nodeKey,
  dispatch,
  depth,
}: NodeRendererProps & { readonly node: ExtensionViewSectionNode; readonly nodeKey: string }) {
  const { colors, spacing } = useTheme();
  const [expanded, setExpanded] = useState(node.defaultExpanded ?? true);
  const sectionAction = node.action ? (
    <ActionButton action={node.action} dispatch={dispatch} testID={`declarative-section-action-${nodeKey}`} />
  ) : undefined;
  const renderedChildren =
    depth < MAX_EXTENSION_VIEW_DEPTH
      ? node.children.map((child, idx) => (
          <DeclarativeNode
            key={child.id ?? `${nodeKey}-${idx}`}
            node={child}
            nodeKey={child.id ?? `${nodeKey}-${idx}`}
            dispatch={dispatch}
            depth={depth + 1}
          />
        ))
      : [];

  if (node.collapsible) {
    return (
      <View testID={`declarative-section-${nodeKey}`} style={{ gap: spacing.sm }}>
        <View style={[styles.sectionHeaderRow, { gap: spacing.sm, paddingHorizontal: spacing.xs }]}>
          <Pressable
            testID={`declarative-section-toggle-${nodeKey}`}
            accessibilityRole="button"
            accessibilityState={{ expanded }}
            onPress={() => setExpanded((prev) => !prev)}
            style={styles.sectionToggle}
          >
            <View style={{ flex: 1, gap: 2 }}>
              <View style={[styles.titleLine, { gap: spacing.xs }]}>
                <Text variant="headline" weight="600">
                  {node.title}
                </Text>
                {node.badge ? <Chip label={node.badge} tone="muted" /> : null}
              </View>
              {node.subtitle ? (
                <Text variant="footnote" tone="secondary">
                  {node.subtitle}
                </Text>
              ) : null}
            </View>
            <Icon name={expanded ? "chevron-up" : "chevron-down"} size={18} color={colors.textSecondary} />
          </Pressable>
          {sectionAction}
        </View>
        {expanded && renderedChildren.length > 0 ? <Section>{renderedChildren}</Section> : null}
      </View>
    );
  }

  if (renderedChildren.length === 0) {
    return (
      <View testID={`declarative-section-${nodeKey}`} style={[styles.sectionHeaderRow, { gap: spacing.sm, paddingHorizontal: spacing.xs }]}>
        <View style={{ flex: 1, gap: 2 }}>
          <View style={[styles.titleLine, { gap: spacing.xs }]}>
            <Text variant="headline" weight="600">
              {node.title}
            </Text>
            {node.badge ? <Chip label={node.badge} tone="muted" /> : null}
          </View>
          {node.subtitle ? (
            <Text variant="footnote" tone="secondary">
              {node.subtitle}
            </Text>
          ) : null}
        </View>
        {sectionAction}
      </View>
    );
  }

  return (
    <View testID={`declarative-section-${nodeKey}`}>
      <Section
        title={node.title}
        subtitle={node.subtitle}
        action={
          node.badge || sectionAction ? (
            <View style={[styles.titleLine, { gap: spacing.xs }]}>
              {node.badge ? <Chip label={node.badge} tone="muted" /> : null}
              {sectionAction}
            </View>
          ) : undefined
        }
      >
        {renderedChildren}
      </Section>
    </View>
  );
}

function KpiGridNodeView({ node, nodeKey }: { readonly node: ExtensionViewKpiGridNode; readonly nodeKey: string }) {
  const { colors, radius, spacing } = useTheme();
  if (node.items.length === 0) return null;
  return (
    <View testID={`declarative-kpi-grid-${nodeKey}`} style={[styles.kpiGrid, { gap: spacing.sm, padding: spacing.md }]}>
      {node.items.map((item, idx) => {
        const itemKey = item.id ?? `${nodeKey}-${idx}`;
        return (
          <View
            key={itemKey}
            testID={`declarative-kpi-${itemKey}`}
            style={[
              styles.kpiCard,
              {
                backgroundColor: colors.surfaceRaised,
                borderRadius: radius.md,
                borderColor: colors.borderDefault,
                padding: spacing.md,
                gap: 2,
              },
            ]}
          >
            <Text variant="caption" tone="secondary" numberOfLines={1}>
              {item.label}
            </Text>
            <Text variant="title" weight="700" tone={mapValueTone(item.tone)} numberOfLines={1}>
              {item.value}
            </Text>
            {item.detail ? (
              <Text variant="footnote" tone="tertiary" numberOfLines={1}>
                {item.detail}
              </Text>
            ) : null}
          </View>
        );
      })}
    </View>
  );
}

function MetricRowNodeView({ node, nodeKey }: { readonly node: ExtensionViewMetricRowNode; readonly nodeKey: string }) {
  return (
    <View testID={`declarative-metric-${nodeKey}`}>
      <ListRow
        title={node.label}
        subtitle={node.detail}
        opens={false}
        trailing={
          <Text variant="headline" weight="600" tone={mapValueTone(node.tone)}>
            {node.value}
          </Text>
        }
      />
    </View>
  );
}

function ToggleRowNodeView({
  node,
  dispatch,
}: {
  readonly node: ExtensionViewToggleRowNode;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const disabled = Boolean(node.disabled);
  return (
    <View testID={`declarative-toggle-${node.id}`}>
      <ListRow
        title={node.label}
        subtitle={node.description}
        opens={false}
        trailing={
          <Toggle
            value={node.checked}
            disabled={disabled}
            label={node.label}
            onChange={(next) => {
              if (disabled) return;
              dispatch({ actionId: node.actionId, value: next });
            }}
          />
        }
      />
    </View>
  );
}

function ListRowNodeView({
  node,
  dispatch,
}: {
  readonly node: ExtensionViewListRowNode;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const icon = resolveOptionalIcon(node.icon);
  const actionId = node.actionId;
  return (
    <View testID={`declarative-list-row-${node.id}`}>
      <ListRow
        title={node.title}
        subtitle={node.subtitle}
        icon={icon}
        destructive={node.tone === "danger"}
        opens={Boolean(actionId)}
        onPress={actionId ? () => dispatch({ actionId, payload: { id: node.id } }) : undefined}
        trailing={node.badge ? <Chip label={node.badge} tone={mapChipTone(node.tone)} /> : undefined}
      />
    </View>
  );
}

function ActionRowNodeView({
  node,
  nodeKey,
  dispatch,
}: {
  readonly node: ExtensionViewActionRowNode;
  readonly nodeKey: string;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const { spacing } = useTheme();
  if (node.actions.length === 0) return null;
  return (
    <View
      testID={`declarative-action-row-${nodeKey}`}
      style={[styles.actionRow, { gap: spacing.sm, paddingHorizontal: spacing.lg, paddingVertical: spacing.md }]}
    >
      {node.actions.map((action) => (
        <ActionButton key={action.id} action={action} dispatch={dispatch} testID={`declarative-action-${action.id}`} />
      ))}
    </View>
  );
}

function NoticeNodeView({
  node,
  nodeKey,
  dispatch,
}: {
  readonly node: ExtensionViewNoticeNode;
  readonly nodeKey: string;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const palette = noticePalette(node.tone, colors);
  return (
    <View
      testID={`declarative-notice-${nodeKey}`}
      accessibilityRole="alert"
      style={[
        styles.notice,
        {
          backgroundColor: palette.bg,
          borderColor: palette.border,
          borderRadius: radius.md,
          padding: spacing.md,
          gap: spacing.sm,
        },
      ]}
    >
      <View style={[styles.noticeHeader, { gap: spacing.sm }]}>
        <Icon name={palette.icon} size={18} color={palette.ink} />
        <View style={{ flex: 1, gap: 2 }}>
          <Text variant="callout" weight="600" style={{ color: palette.ink }}>
            {node.title}
          </Text>
          {node.body ? (
            <Text variant="footnote" tone="secondary">
              {node.body}
            </Text>
          ) : null}
        </View>
      </View>
      {node.action ? (
        <ActionButton action={node.action} dispatch={dispatch} testID={`declarative-notice-action-${node.action.id}`} />
      ) : null}
    </View>
  );
}

function FieldNodeView({
  node,
  dispatch,
}: {
  readonly node: ExtensionViewFieldNode;
  readonly dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const disabled = Boolean(node.disabled);
  return (
    <View testID={`declarative-field-${node.id}`} style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.md, gap: spacing.xs }}>
      <Text variant="footnote" weight="600" tone="secondary">
        {node.label}
      </Text>
      {node.fieldKind === "select" ? (
        <View style={[styles.selectRow, { gap: spacing.xs }]} accessibilityRole="radiogroup" accessibilityLabel={node.label}>
          {(node.options ?? []).map((option) => {
            const selected = String(node.value) === option.value;
            return (
              <Pressable
                key={option.value}
                testID={`declarative-field-${node.id}-option-${option.value}`}
                accessibilityRole="radio"
                accessibilityState={{ selected, disabled }}
                disabled={disabled}
                onPress={() => {
                  if (disabled) return;
                  dispatch({ actionId: node.actionId, value: option.value });
                }}
                style={[
                  styles.selectOption,
                  {
                    borderRadius: radius.pill,
                    borderColor: selected ? colors.accent : colors.borderDefault,
                    backgroundColor: selected ? colors.accent : colors.controlFill,
                    paddingHorizontal: spacing.md,
                    paddingVertical: spacing.xs + 2,
                    opacity: disabled ? 0.5 : 1,
                  },
                ]}
              >
                <Text variant="footnote" weight="600" style={{ color: selected ? colors.onAccent : colors.text }}>
                  {option.label}
                </Text>
              </Pressable>
            );
          })}
        </View>
      ) : (
        <TextField
          testID={`declarative-field-input-${node.id}`}
          value={String(node.value)}
          placeholder={node.placeholder}
          editable={!disabled}
          keyboardType={node.fieldKind === "number" ? "numeric" : "default"}
          accessibilityLabel={node.label}
          onChangeText={(nextText) => {
            if (disabled) return;
            if (node.fieldKind === "number") {
              const trimmed = nextText.trim();
              const parsed = Number(trimmed);
              const value = trimmed !== "" && Number.isFinite(parsed) ? parsed : nextText;
              dispatch({ actionId: node.actionId, value });
              return;
            }
            dispatch({ actionId: node.actionId, value: nextText });
          }}
        />
      )}
    </View>
  );
}

function DeclarativeNode({
  node,
  nodeKey,
  dispatch,
  depth,
}: NodeRendererProps & { readonly node: ExtensionViewNode; readonly nodeKey: string }) {
  if (depth > MAX_EXTENSION_VIEW_DEPTH) return null;
  switch (node.kind) {
    case "section":
      return <SectionNodeView node={node} nodeKey={nodeKey} dispatch={dispatch} depth={depth} />;
    case "kpi_grid":
      return <KpiGridNodeView node={node} nodeKey={nodeKey} />;
    case "metric_row":
      return <MetricRowNodeView node={node} nodeKey={nodeKey} />;
    case "toggle_row":
      return <ToggleRowNodeView node={node} dispatch={dispatch} />;
    case "list_row":
      return <ListRowNodeView node={node} dispatch={dispatch} />;
    case "action_row":
      return <ActionRowNodeView node={node} nodeKey={nodeKey} dispatch={dispatch} />;
    case "notice":
      return <NoticeNodeView node={node} nodeKey={nodeKey} dispatch={dispatch} />;
    case "field":
      return <FieldNodeView node={node} dispatch={dispatch} />;
  }
}

/**
 * Renders any JSON-serializable [`ExtensionViewDocument`] or reactive [`DeclarativeViewProvider`]
 * using OpenSecond Mobile's native `@/ui` primitives and active theme tokens.
 */
export function DeclarativeExtensionView({ provider, document, onAction, style, testID }: DeclarativeExtensionViewProps) {
  const { spacing } = useTheme();
  const providerDoc = useProviderDocument(provider);
  const resolvedDoc = providerDoc ?? document ?? null;

  const dispatch = useCallback(
    (event: ExtensionViewActionEvent) => {
      invokeHandler(provider?.onAction?.bind(provider), event, `DeclarativeExtensionView: provider action ${event.actionId}`);
      invokeHandler(onAction, event, `DeclarativeExtensionView: action ${event.actionId}`);
    },
    [provider, onAction],
  );

  if (!resolvedDoc) return null;

  return (
    <View testID={testID ?? `declarative-view-${resolvedDoc.id}`} style={[styles.root, { gap: spacing.md }, style]}>
      {resolvedDoc.title ? (
        <Text variant="title" weight="700">
          {resolvedDoc.title}
        </Text>
      ) : null}
      {resolvedDoc.nodes.length === 0 ? (
        resolvedDoc.emptyText ? (
          <View testID={`declarative-empty-${resolvedDoc.id}`} style={{ paddingVertical: spacing.lg, paddingHorizontal: spacing.md }}>
            <Text variant="callout" tone="secondary" align="center">
              {resolvedDoc.emptyText}
            </Text>
          </View>
        ) : null
      ) : (
        resolvedDoc.nodes.map((node, idx) => (
          <DeclarativeNode
            key={node.id ?? `${resolvedDoc.id}-${idx}`}
            node={node}
            nodeKey={node.id ?? `${resolvedDoc.id}-${idx}`}
            dispatch={dispatch}
            depth={1}
          />
        ))
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  root: { flexDirection: "column" },
  sectionHeaderRow: { flexDirection: "row", alignItems: "center" },
  sectionToggle: { flex: 1, flexDirection: "row", alignItems: "center", gap: 8 },
  titleLine: { flexDirection: "row", alignItems: "center", flexWrap: "wrap" },
  kpiGrid: { flexDirection: "row", flexWrap: "wrap" },
  kpiCard: { flexGrow: 1, minWidth: 112, borderWidth: 1 },
  actionRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  notice: { borderWidth: 1 },
  noticeHeader: { flexDirection: "row", alignItems: "flex-start" },
  selectRow: { flexDirection: "row", flexWrap: "wrap" },
  selectOption: { borderWidth: 1 },
});
