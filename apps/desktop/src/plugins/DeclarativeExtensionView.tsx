import { useCallback, useId, useSyncExternalStore } from "react";
import type {
  DeclarativeViewProvider,
  ExtensionViewAction,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
  ExtensionViewTone,
} from "@opensecond/client-kernel/ui";
import { Badge, Button, Card, CardBody, cn, Input, ListRow, Section, Switch } from "@/design-system/index.ts";

export interface DeclarativeExtensionViewProps {
  document?: ExtensionViewDocument;
  provider?: DeclarativeViewProvider;
  onAction?: (event: ExtensionViewActionEvent) => void | Promise<void>;
  className?: string;
}

const MAX_DEPTH = 16;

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

function renderActionButton(action: ExtensionViewAction, dispatch: (event: ExtensionViewActionEvent) => void, key?: string) {
  return (
    <Button
      key={key ?? action.id}
      size="sm"
      variant={action.variant ?? "secondary"}
      disabled={action.disabled}
      loading={action.loading}
      onClick={() => {
        if (action.disabled || action.loading) return;
        dispatch({ actionId: action.id });
      }}
    >
      {action.label}
    </Button>
  );
}

function DeclarativeFieldNode({
  node,
  dispatch,
}: {
  node: Extract<ExtensionViewNode, { kind: "field" }>;
  dispatch: (event: ExtensionViewActionEvent) => void;
}) {
  const selectId = useId();

  if (node.fieldKind === "select") {
    return (
      <div className="flex w-full flex-col gap-1.5">
        <label htmlFor={selectId} className="text-caption font-medium text-[var(--eh-text-muted)]">
          {node.label}
        </label>
        <select
          id={selectId}
          value={String(node.value)}
          disabled={node.disabled}
          onChange={(e) => dispatch({ actionId: node.actionId, value: e.target.value })}
          className={cn(
            "h-[var(--eh-control-h-sm)] w-full rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)]",
            "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
            "disabled:opacity-50",
          )}
        >
          {(node.options ?? []).map((opt) => (
            <option key={opt.value} value={opt.value}>
              {opt.label}
            </option>
          ))}
        </select>
      </div>
    );
  }

  return (
    <Input
      inputSize="sm"
      label={node.label}
      type={node.fieldKind}
      value={String(node.value)}
      placeholder={node.placeholder}
      disabled={node.disabled}
      onChange={(e) => {
        const raw = e.target.value;
        if (node.fieldKind === "number") {
          const parsed = Number(raw);
          if (raw.trim() !== "" && Number.isFinite(parsed)) {
            dispatch({ actionId: node.actionId, value: parsed });
          } else {
            dispatch({ actionId: node.actionId, value: raw });
          }
          return;
        }
        dispatch({ actionId: node.actionId, value: raw });
      }}
    />
  );
}

function renderNode(node: ExtensionViewNode, key: string, depth: number, dispatch: (event: ExtensionViewActionEvent) => void) {
  if (depth > MAX_DEPTH) return null;

  switch (node.kind) {
    case "section": {
      const action =
        node.badge || node.action ? (
          <div className="flex items-center gap-1.5">
            {node.badge && <Badge tone="neutral">{node.badge}</Badge>}
            {node.action && renderActionButton(node.action, dispatch)}
          </div>
        ) : undefined;
      return (
        <Section
          key={key}
          title={node.title}
          collapsible={Boolean(node.collapsible)}
          defaultExpanded={node.defaultExpanded ?? true}
          action={action}
        >
          {node.subtitle && <p className="px-2 text-caption text-[var(--eh-text-muted)]">{node.subtitle}</p>}
          <div className="flex flex-col gap-2">
            {node.children.map((child, idx) => renderNode(child, child.id ?? `${key}-${idx}`, depth + 1, dispatch))}
          </div>
        </Section>
      );
    }
    case "kpi_grid":
      return (
        <div key={key} className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {node.items.map((item, idx) => {
            const tone = item.tone ?? "neutral";
            return (
              <Card key={item.id ?? `${key}-kpi-${idx}`} className="p-2.5">
                <div className="text-micro text-[var(--eh-text-faint)]">{item.label}</div>
                <div className={cn("mt-0.5 text-body font-semibold tabular-nums", VALUE_TONE_CLASSES[tone])}>{item.value}</div>
                {item.detail && <div className="mt-0.5 text-caption text-[var(--eh-text-muted)]">{item.detail}</div>}
              </Card>
            );
          })}
        </div>
      );
    case "metric_row": {
      const tone = node.tone ?? "neutral";
      return (
        <div
          key={key}
          className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2"
        >
          <div className="min-w-0">
            <div className="text-list font-medium text-[var(--eh-text)]">{node.label}</div>
            {node.detail && <div className="text-caption text-[var(--eh-text-muted)]">{node.detail}</div>}
          </div>
          <span className={cn("shrink-0 text-list font-semibold tabular-nums", VALUE_TONE_CLASSES[tone])}>{node.value}</span>
        </div>
      );
    }
    case "toggle_row":
      return (
        <div
          key={key}
          className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] px-3 py-2.5"
        >
          <div className="min-w-0">
            <div className="text-list font-medium text-[var(--eh-text)]">{node.label}</div>
            {node.description && <div className="text-caption text-[var(--eh-text-muted)]">{node.description}</div>}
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
          title={node.title}
          subtitle={node.subtitle}
          trailing={node.badge ? <Badge tone={node.tone ?? "neutral"}>{node.badge}</Badge> : undefined}
          onClick={node.actionId ? () => dispatch({ actionId: node.actionId!, value: node.id }) : undefined}
        />
      );
    case "action_row":
      return (
        <div key={key} className="flex flex-wrap items-center gap-2">
          {node.actions.map((action) => renderActionButton(action, dispatch))}
        </div>
      );
    case "notice":
      return (
        <div
          key={key}
          role={node.tone === "danger" ? "alert" : "status"}
          className={cn("flex items-start justify-between gap-3 rounded-[var(--eh-radius-md)] border px-3 py-2", NOTICE_CLASSES[node.tone])}
        >
          <div className="min-w-0">
            <div className="text-list font-semibold">{node.title}</div>
            {node.body && <div className="mt-0.5 text-caption opacity-90">{node.body}</div>}
          </div>
          {node.action && <div className="shrink-0">{renderActionButton(node.action, dispatch)}</div>}
        </div>
      );
    case "field":
      return <DeclarativeFieldNode key={key} node={node} dispatch={dispatch} />;
  }
}

/**
 * Standalone Desktop renderer for `@opensecond/client-kernel/ui` declarative extension documents.
 * Deliberately kept out of Entry JS and `PluginSlot.tsx` so lazy extension views load on demand.
 */
export function DeclarativeExtensionView({ document: staticDoc, provider, onAction, className }: DeclarativeExtensionViewProps) {
  const subscribe = useCallback((listener: () => void) => (provider ? provider.subscribe(listener) : noopSubscribe()), [provider]);
  const getSnapshot = useCallback(() => (provider ? provider.getDocument() : staticDoc), [provider, staticDoc]);
  const doc = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  const dispatch = useCallback(
    (event: ExtensionViewActionEvent) => {
      const handler = onAction ?? provider?.onAction?.bind(provider);
      if (!handler) return;
      try {
        const res = handler(event);
        if (res) {
          Promise.resolve(res).catch(() => undefined);
        }
      } catch {
        // Isolate host callback failures from declarative rendering.
      }
    },
    [onAction, provider],
  );

  if (!doc) return null;

  return (
    <Card data-testid={`declarative-view-${doc.id}`} className={className}>
      <CardBody className="flex flex-col gap-3">
        {doc.title && <h2 className="text-section-title font-semibold text-[var(--eh-text)]">{doc.title}</h2>}
        {doc.nodes.length === 0 ? (
          doc.emptyText ? (
            <p className="py-2 text-caption text-[var(--eh-text-faint)]">{doc.emptyText}</p>
          ) : null
        ) : (
          <div className="flex flex-col gap-3">
            {doc.nodes.map((node, idx) => renderNode(node, node.id ?? `${doc.id}-${idx}`, 1, dispatch))}
          </div>
        )}
      </CardBody>
    </Card>
  );
}
