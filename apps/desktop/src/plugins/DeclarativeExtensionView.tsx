import { useCallback, useId, useMemo, useState, useSyncExternalStore } from "react";
import type {
  DeclarativeViewProvider,
  ExtensionViewAction,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
  ExtensionViewTone,
} from "@opensecond/client-kernel/ui";
import { Badge, Button, Card, CardBody, cn, Input, ListRow, Section, SegmentedControl, Switch } from "@/design-system/index.ts";

export type DeclarativeNodeTestIdResolver = Readonly<Record<string, string>> | ((nodeId: string) => string | undefined);
export type DeclarativeActionTestIdResolver =
  Readonly<Record<string, string>> | ((actionId: string, ownerNodeId?: string) => string | undefined);

export interface DeclarativeExtensionViewProps {
  document?: ExtensionViewDocument;
  provider?: DeclarativeViewProvider;
  onAction?: (event: ExtensionViewActionEvent) => void | Promise<void>;
  className?: string;
  testId?: string;
  bare?: boolean;
  nodeTestIdMap?: DeclarativeNodeTestIdResolver;
  actionTestIdMap?: DeclarativeActionTestIdResolver;
  segmentedFieldIds?: readonly string[];
}

interface RenderNodeContext {
  readonly nodeTestIdMap?: DeclarativeNodeTestIdResolver;
  readonly actionTestIdMap?: DeclarativeActionTestIdResolver;
  readonly segmentedFieldIds: ReadonlySet<string>;
}

interface RenderNodeOptions {
  readonly testIdOverride?: string;
  readonly className?: string;
}

const MAX_DEPTH = 16;
const EMPTY_SEGMENTED_FIELDS: ReadonlySet<string> = new Set();
const ROW_BASE = "flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3";
const MUTED_CAPTION = "text-caption text-[var(--eh-text-muted)]";
const FIELD_WRAP = "flex w-full flex-col gap-1.5";
const FIELD_LABEL_CLS = "text-caption font-medium text-[var(--eh-text-muted)]";

const VALUE_TONE_CLASSES: Record<ExtensionViewTone, string> = {
  neutral: "text-[var(--eh-text)]",
  success: "text-[var(--eh-success-text)]",
  warn: "text-[var(--eh-warn-text)]",
  danger: "text-[var(--eh-danger-text)]",
};

const NOTICE_CLASSES: Record<ExtensionViewTone, string> = {
  neutral: "border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] text-[var(--eh-text)]",
  success: "border-[var(--eh-border-subtle)] bg-[var(--eh-success-soft)] text-[var(--eh-success-text)]",
  warn: "border-[var(--eh-border-subtle)] bg-[var(--eh-warn-soft)] text-[var(--eh-warn-text)]",
  danger: "border-[var(--eh-danger)] bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]",
};

const noopSubscribe = () => () => undefined;

function resolveNodeTestId(nodeId: string | undefined, map: DeclarativeNodeTestIdResolver | undefined): string | undefined {
  if (!nodeId) return undefined;
  const mapped = typeof map === "function" ? map(nodeId) : map?.[nodeId];
  return mapped || nodeId;
}

function resolveActionTestId(
  actionId: string,
  ownerNodeId: string | undefined,
  isNoticeAction: boolean,
  map: DeclarativeActionTestIdResolver | undefined,
): string {
  const mapped = typeof map === "function" ? map(actionId, ownerNodeId) : map?.[actionId];
  return mapped || (isNoticeAction && ownerNodeId ? `${ownerNodeId}-action` : actionId);
}

function renderActionButton(action: ExtensionViewAction, dispatch: (event: ExtensionViewActionEvent) => void, testId: string) {
  return (
    <Button
      key={action.id}
      data-testid={testId}
      size="sm"
      variant={action.variant ?? "secondary"}
      disabled={action.disabled}
      loading={action.loading}
      onClick={() => {
        if (!action.disabled && !action.loading) dispatch({ actionId: action.id });
      }}
    >
      {action.label}
    </Button>
  );
}

function DeclarativeSectionNode({
  node,
  nodeKey,
  depth,
  dispatch,
  ctx,
  testId,
  className,
}: {
  node: Extract<ExtensionViewNode, { kind: "section" }>;
  nodeKey: string;
  depth: number;
  dispatch: (event: ExtensionViewActionEvent) => void;
  ctx: RenderNodeContext;
  testId?: string;
  className?: string;
}) {
  const defaultExpanded = node.defaultExpanded ?? true;
  const [collapseState, setCollapseState] = useState<{ defaultExpanded: boolean; userExpanded: boolean | null }>({
    defaultExpanded,
    userExpanded: null,
  });
  const expanded = (collapseState.defaultExpanded === defaultExpanded ? collapseState.userExpanded : null) ?? defaultExpanded;

  const action =
    node.badge || node.action ? (
      <div className="flex items-center gap-1.5">
        {node.badge && <Badge tone="neutral">{node.badge}</Badge>}
        {node.action && renderActionButton(node.action, dispatch, resolveActionTestId(node.action.id, node.id, false, ctx.actionTestIdMap))}
      </div>
    ) : undefined;

  return (
    <Section
      data-testid={testId}
      className={className}
      title={node.title}
      collapsible={Boolean(node.collapsible)}
      expanded={node.collapsible ? expanded : undefined}
      onToggle={node.collapsible ? () => setCollapseState({ defaultExpanded, userExpanded: !expanded }) : undefined}
      action={action}
    >
      {node.subtitle && <p className={cn("px-2", MUTED_CAPTION)}>{node.subtitle}</p>}
      <div className="flex flex-col gap-2">
        {node.children.map((child, idx) => renderNode(child, child.id ?? `${nodeKey}-${idx}`, depth + 1, dispatch, ctx))}
      </div>
    </Section>
  );
}

function DeclarativeFieldNode({
  node,
  dispatch,
  testId,
  segmented,
}: {
  node: Extract<ExtensionViewNode, { kind: "field" }>;
  dispatch: (event: ExtensionViewActionEvent) => void;
  testId?: string;
  segmented: boolean;
}) {
  const selectId = useId();

  if (node.fieldKind === "select") {
    const options = node.options ?? [];
    return (
      <div data-testid={testId} className={FIELD_WRAP}>
        {segmented ? (
          <>
            <span className={FIELD_LABEL_CLS}>{node.label}</span>
            <SegmentedControl
              size="sm"
              aria-label={node.label}
              value={String(node.value)}
              options={options.map((opt) => ({ value: opt.value, label: opt.label, disabled: node.disabled }))}
              onChange={(value) => dispatch({ actionId: node.actionId, value })}
            />
          </>
        ) : (
          <>
            <label htmlFor={selectId} className={FIELD_LABEL_CLS}>
              {node.label}
            </label>
            <select
              id={selectId}
              value={String(node.value)}
              disabled={node.disabled}
              onChange={(e) => dispatch({ actionId: node.actionId, value: e.target.value })}
              className="h-[var(--eh-control-h-sm)] w-full rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)] disabled:opacity-50"
            >
              {options.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </>
        )}
      </div>
    );
  }

  return (
    <Input
      data-testid={testId}
      inputSize="sm"
      label={node.label}
      type={node.fieldKind}
      value={String(node.value)}
      placeholder={node.placeholder}
      disabled={node.disabled}
      onChange={(e) => {
        const raw = e.target.value;
        const parsed = node.fieldKind === "number" && raw.trim() !== "" ? Number(raw) : NaN;
        dispatch({ actionId: node.actionId, value: Number.isFinite(parsed) ? parsed : raw });
      }}
    />
  );
}

function renderNode(
  node: ExtensionViewNode,
  key: string,
  depth: number,
  dispatch: (event: ExtensionViewActionEvent) => void,
  ctx: RenderNodeContext,
  options?: RenderNodeOptions,
) {
  if (depth > MAX_DEPTH) return null;

  const resolvedTestId = options?.testIdOverride ?? resolveNodeTestId(node.id, ctx.nodeTestIdMap);

  switch (node.kind) {
    case "section":
      return (
        <DeclarativeSectionNode
          key={key}
          node={node}
          nodeKey={key}
          depth={depth}
          dispatch={dispatch}
          ctx={ctx}
          testId={resolvedTestId}
          className={options?.className}
        />
      );
    case "kpi_grid":
      return (
        <div key={key} data-testid={resolvedTestId} className={cn("grid grid-cols-2 gap-2 sm:grid-cols-4", options?.className)}>
          {node.items.map((item, idx) => (
            <Card key={item.id ?? `${key}-kpi-${idx}`} data-testid={resolveNodeTestId(item.id, ctx.nodeTestIdMap)} className="p-2.5">
              <div className="text-micro text-[var(--eh-text-faint)]">{item.label}</div>
              <div className={cn("mt-0.5 text-body font-semibold tabular-nums", VALUE_TONE_CLASSES[item.tone ?? "neutral"])}>
                {item.value}
              </div>
              {item.detail && <div className={cn("mt-0.5", MUTED_CAPTION)}>{item.detail}</div>}
            </Card>
          ))}
        </div>
      );
    case "metric_row":
      return (
        <div key={key} data-testid={resolvedTestId} className={cn(ROW_BASE, "bg-[var(--eh-inset-bg)] py-2", options?.className)}>
          <div className="min-w-0">
            <div className="text-list font-medium text-[var(--eh-text)]">{node.label}</div>
            {node.detail && <div className={MUTED_CAPTION}>{node.detail}</div>}
          </div>
          <span className={cn("shrink-0 text-list font-semibold tabular-nums", VALUE_TONE_CLASSES[node.tone ?? "neutral"])}>
            {node.value}
          </span>
        </div>
      );
    case "toggle_row":
      return (
        <div key={key} data-testid={resolvedTestId} className={cn(ROW_BASE, "bg-[var(--eh-card-bg)] py-2.5", options?.className)}>
          <div className="min-w-0">
            <div className="text-list font-medium text-[var(--eh-text)]">{node.label}</div>
            {node.description && <div className={MUTED_CAPTION}>{node.description}</div>}
          </div>
          <Switch
            checked={node.checked}
            disabled={node.disabled}
            aria-label={node.label}
            onCheckedChange={(checked) => dispatch({ actionId: node.actionId, value: checked })}
          />
        </div>
      );
    case "list_row":
      return (
        <ListRow
          key={key}
          data-testid={resolvedTestId}
          className={options?.className}
          title={node.title}
          subtitle={node.subtitle}
          trailing={node.badge ? <Badge tone={node.tone ?? "neutral"}>{node.badge}</Badge> : undefined}
          onClick={node.actionId ? () => dispatch({ actionId: node.actionId!, value: node.id }) : undefined}
        />
      );
    case "action_row":
      return (
        <div key={key} data-testid={resolvedTestId} className={cn("flex flex-wrap items-center gap-2", options?.className)}>
          {node.actions.map((action) =>
            renderActionButton(action, dispatch, resolveActionTestId(action.id, node.id, false, ctx.actionTestIdMap)),
          )}
        </div>
      );
    case "notice":
      return (
        <div
          key={key}
          data-testid={resolvedTestId}
          role={node.tone === "danger" ? "alert" : "status"}
          className={cn(
            "flex items-start justify-between gap-3 rounded-[var(--eh-radius-md)] border px-3 py-2",
            NOTICE_CLASSES[node.tone],
            options?.className,
          )}
        >
          <div className="min-w-0">
            <div className="text-list font-semibold">{node.title}</div>
            {node.body && <div className="mt-0.5 text-caption opacity-90">{node.body}</div>}
          </div>
          {node.action && (
            <div className="shrink-0">
              {renderActionButton(node.action, dispatch, resolveActionTestId(node.action.id, node.id, true, ctx.actionTestIdMap))}
            </div>
          )}
        </div>
      );
    case "field":
      return (
        <DeclarativeFieldNode
          key={key}
          node={node}
          dispatch={dispatch}
          testId={resolvedTestId}
          segmented={ctx.segmentedFieldIds.has(node.id)}
        />
      );
  }
}

/**
 * Standalone Desktop renderer for `@opensecond/client-kernel/ui` declarative extension documents.
 * Deliberately kept out of Entry JS and `PluginSlot.tsx` so lazy extension views load on demand.
 */
export function DeclarativeExtensionView({
  document: staticDoc,
  provider,
  onAction,
  className,
  testId,
  bare = false,
  nodeTestIdMap,
  actionTestIdMap,
  segmentedFieldIds,
}: DeclarativeExtensionViewProps) {
  const subscribe = useCallback((listener: () => void) => (provider ? provider.subscribe(listener) : noopSubscribe()), [provider]);
  const getSnapshot = useCallback(() => (provider ? provider.getDocument() : staticDoc), [provider, staticDoc]);
  const doc = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  const dispatch = useCallback(
    (event: ExtensionViewActionEvent) => {
      const handler = onAction ?? provider?.onAction?.bind(provider);
      if (!handler) return;
      try {
        const res = handler(event);
        if (res) Promise.resolve(res).catch(() => undefined);
      } catch {
        // Isolate host callback failures from declarative rendering.
      }
    },
    [onAction, provider],
  );

  const renderCtx = useMemo<RenderNodeContext>(
    () => ({
      nodeTestIdMap,
      actionTestIdMap,
      segmentedFieldIds: segmentedFieldIds ? new Set(segmentedFieldIds) : EMPTY_SEGMENTED_FIELDS,
    }),
    [nodeTestIdMap, actionTestIdMap, segmentedFieldIds],
  );

  if (!doc) return null;

  const rootTestId = testId ?? `declarative-view-${doc.id}`;
  const renderEmpty = (extraTestId?: string, extraClass?: string) =>
    doc.emptyText ? (
      <p data-testid={extraTestId} className={cn("py-2 text-caption text-[var(--eh-text-faint)]", extraClass)}>
        {doc.emptyText}
      </p>
    ) : null;
  const renderNodes = (extraTestId?: string, extraClass?: string) => (
    <div data-testid={extraTestId} className={cn("flex flex-col gap-3", extraClass)}>
      {doc.nodes.map((node, idx) => renderNode(node, node.id ?? `${doc.id}-${idx}`, 1, dispatch, renderCtx))}
    </div>
  );

  if (bare) {
    if (doc.nodes.length === 0) return renderEmpty(rootTestId, className);
    if (doc.nodes.length === 1) {
      const firstNode = doc.nodes[0]!;
      return renderNode(firstNode, firstNode.id ?? `${doc.id}-0`, 1, dispatch, renderCtx, { testIdOverride: testId, className });
    }
    return renderNodes(rootTestId, className);
  }

  return (
    <Card data-testid={rootTestId} className={className}>
      <CardBody className="flex flex-col gap-3">
        {doc.title && <h2 className="text-section-title font-semibold text-[var(--eh-text)]">{doc.title}</h2>}
        {doc.nodes.length === 0 ? renderEmpty() : renderNodes()}
      </CardBody>
    </Card>
  );
}
