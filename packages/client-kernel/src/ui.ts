/** Maximum nesting depth allowed for `section` trees inside an `ExtensionViewDocument`. */
export const MAX_EXTENSION_VIEW_DEPTH = 16;

/** Semantic tone shared across declarative KPIs, metrics, list rows, and notices. */
export type ExtensionViewTone = "neutral" | "success" | "warn" | "danger";

/** Declarative button/action descriptor rendered by host shells. */
export interface ExtensionViewAction {
  readonly id: string;
  readonly label: string;
  readonly variant?: "primary" | "secondary" | "ghost";
  readonly disabled?: boolean;
  readonly loading?: boolean;
}

/** Single KPI entry inside a [`ExtensionViewKpiGridNode`]. */
export interface ExtensionViewKpiItem {
  readonly id?: string;
  readonly label: string;
  readonly value: string;
  readonly detail?: string;
  readonly tone?: ExtensionViewTone;
}

/** Option item for a select-kind [`ExtensionViewFieldNode`]. */
export interface ExtensionViewFieldOption {
  readonly value: string;
  readonly label: string;
}

/** Collapsible or static container node grouping nested declarative view nodes. */
export interface ExtensionViewSectionNode {
  readonly kind: "section";
  readonly id?: string;
  readonly title: string;
  readonly subtitle?: string;
  readonly badge?: string;
  readonly collapsible?: boolean;
  readonly defaultExpanded?: boolean;
  readonly action?: ExtensionViewAction;
  readonly children: readonly ExtensionViewNode[];
}

/** Multi-item KPI summary grid node. */
export interface ExtensionViewKpiGridNode {
  readonly kind: "kpi_grid";
  readonly id?: string;
  readonly items: readonly ExtensionViewKpiItem[];
}

/** Single key-value metric row node. */
export interface ExtensionViewMetricRowNode {
  readonly kind: "metric_row";
  readonly id?: string;
  readonly label: string;
  readonly value: string;
  readonly detail?: string;
  readonly tone?: ExtensionViewTone;
}

/** Boolean toggle control row node bound to an `actionId`. */
export interface ExtensionViewToggleRowNode {
  readonly kind: "toggle_row";
  readonly id: string;
  readonly label: string;
  readonly description?: string;
  readonly checked: boolean;
  readonly disabled?: boolean;
  readonly actionId: string;
}

/** Clickable or static list item row node. */
export interface ExtensionViewListRowNode {
  readonly kind: "list_row";
  readonly id: string;
  readonly title: string;
  readonly subtitle?: string;
  readonly badge?: string;
  readonly tone?: ExtensionViewTone;
  readonly icon?: string;
  readonly actionId?: string;
}

/** Horizontal row of declarative actions. */
export interface ExtensionViewActionRowNode {
  readonly kind: "action_row";
  readonly id?: string;
  readonly actions: readonly ExtensionViewAction[];
}

/** Status banner or inline callout notice node. */
export interface ExtensionViewNoticeNode {
  readonly kind: "notice";
  readonly id?: string;
  readonly tone: ExtensionViewTone;
  readonly title: string;
  readonly body?: string;
  readonly action?: ExtensionViewAction;
}

/** Editable text, number, or select field node bound to an `actionId`. */
export interface ExtensionViewFieldNode {
  readonly kind: "field";
  readonly id: string;
  readonly label: string;
  readonly fieldKind: "text" | "number" | "select";
  readonly value: string | number;
  readonly placeholder?: string;
  readonly options?: readonly ExtensionViewFieldOption[];
  readonly disabled?: boolean;
  readonly actionId: string;
}

/** Pure JSON-serializable discriminated union of all declarative extension view node kinds. */
export type ExtensionViewNode =
  | ExtensionViewSectionNode
  | ExtensionViewKpiGridNode
  | ExtensionViewMetricRowNode
  | ExtensionViewToggleRowNode
  | ExtensionViewListRowNode
  | ExtensionViewActionRowNode
  | ExtensionViewNoticeNode
  | ExtensionViewFieldNode;

/** Top-level declarative UI tree emitted by an extension view provider. */
export interface ExtensionViewDocument {
  readonly id: string;
  readonly title?: string;
  readonly nodes: readonly ExtensionViewNode[];
  readonly emptyText?: string;
}

/** Action event dispatched by a host shell back to a [`DeclarativeViewProvider`]. */
export interface ExtensionViewActionEvent {
  readonly actionId: string;
  readonly value?: string | number | boolean;
  readonly payload?: unknown;
}

/** Framework-neutral subscription and action contract for declarative extension views. */
export interface DeclarativeViewProvider {
  subscribe(listener: () => void): () => void;
  getDocument(): ExtensionViewDocument;
  onAction?(event: ExtensionViewActionEvent): void | Promise<void>;
}

const VALID_TONES = new Set<string>(["neutral", "success", "warn", "danger"]);
const VALID_ACTION_VARIANTS = new Set<string>(["primary", "secondary", "ghost"]);
const VALID_FIELD_KINDS = new Set<string>(["text", "number", "select"]);

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim() !== "";
}

function isArrayValue(value: unknown): boolean {
  return Array.isArray(value);
}

function validateTone(tone: unknown, docId: string, context: string): void {
  if (typeof tone !== "string" || !VALID_TONES.has(tone)) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} has invalid tone.`);
  }
}

function validateAction(action: unknown, docId: string, context: string): void {
  if (typeof action !== "object" || action === null) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action must be an object.`);
  }
  const candidate = action as { readonly id?: unknown; readonly label?: unknown; readonly variant?: unknown };
  if (!isNonEmptyString(candidate.id)) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action must have a non-empty id.`);
  }
  if (!isNonEmptyString(candidate.label)) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action "${candidate.id}" must have a non-empty label.`);
  }
  if (candidate.variant !== undefined && (typeof candidate.variant !== "string" || !VALID_ACTION_VARIANTS.has(candidate.variant))) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action "${candidate.id}" has invalid variant.`);
  }
}

function validateNode(node: ExtensionViewNode, depth: number, docId: string): void {
  if (depth > MAX_EXTENSION_VIEW_DEPTH) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": nesting depth ${depth} exceeds maximum of ${MAX_EXTENSION_VIEW_DEPTH}.`);
  }
  if (typeof node !== "object" || node === null) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": node at depth ${depth} must be an object.`);
  }

  switch (node.kind) {
    case "section": {
      if (node.action !== undefined) {
        validateAction(node.action, docId, `section at depth ${depth}`);
      }
      if (!isArrayValue(node.children)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": section at depth ${depth} must have a children array.`);
      }
      for (const child of node.children) {
        validateNode(child, depth + 1, docId);
      }
      return;
    }
    case "kpi_grid": {
      if (!isArrayValue(node.items)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": kpi_grid at depth ${depth} must have an items array.`);
      }
      for (const item of node.items) {
        if (typeof item !== "object" || item === null) {
          throw new Error(`Invalid ExtensionViewDocument "${docId}": kpi_grid item at depth ${depth} must be an object.`);
        }
        if (item.tone !== undefined) {
          validateTone(item.tone, docId, `kpi_grid item at depth ${depth}`);
        }
      }
      return;
    }
    case "metric_row": {
      if (node.tone !== undefined) {
        validateTone(node.tone, docId, `metric_row at depth ${depth}`);
      }
      return;
    }
    case "toggle_row": {
      if (!isNonEmptyString(node.id)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": toggle_row at depth ${depth} must have a non-empty id.`);
      }
      if (!isNonEmptyString(node.actionId)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": toggle_row "${node.id}" must have a non-empty actionId.`);
      }
      return;
    }
    case "list_row": {
      if (!isNonEmptyString(node.id)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": list_row at depth ${depth} must have a non-empty id.`);
      }
      if (node.actionId !== undefined && !isNonEmptyString(node.actionId)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": list_row "${node.id}" actionId must be non-empty when provided.`);
      }
      if (node.tone !== undefined) {
        validateTone(node.tone, docId, `list_row "${node.id}"`);
      }
      return;
    }
    case "action_row": {
      if (!isArrayValue(node.actions)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": action_row at depth ${depth} must have an actions array.`);
      }
      for (const action of node.actions) {
        validateAction(action, docId, `action_row at depth ${depth}`);
      }
      return;
    }
    case "notice": {
      validateTone(node.tone, docId, `notice at depth ${depth}`);
      if (node.action !== undefined) {
        validateAction(node.action, docId, `notice at depth ${depth}`);
      }
      return;
    }
    case "field": {
      if (!isNonEmptyString(node.id)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": field at depth ${depth} must have a non-empty id.`);
      }
      if (!isNonEmptyString(node.actionId)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": field "${node.id}" must have a non-empty actionId.`);
      }
      if (typeof node.fieldKind !== "string" || !VALID_FIELD_KINDS.has(node.fieldKind)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": field "${node.id}" has invalid fieldKind.`);
      }
      if (node.fieldKind === "select" && (!Array.isArray(node.options) || node.options.length === 0)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": select field "${node.id}" must declare at least one option.`);
      }
      return;
    }
    default: {
      const unknownKind = (node as { readonly kind?: unknown }).kind;
      const formattedKind = typeof unknownKind === "string" ? unknownKind : typeof unknownKind;
      throw new Error(`Invalid ExtensionViewDocument "${docId}": unknown node kind "${formattedKind}" at depth ${depth}.`);
    }
  }
}

/** Validates an [`ExtensionViewDocument`] and throws `Error` on any structural or semantic violation. */
export function validateExtensionViewDocument(doc: ExtensionViewDocument): void {
  if (typeof doc !== "object" || doc === null) {
    throw new Error("Invalid ExtensionViewDocument: expected an object.");
  }
  if (!isNonEmptyString(doc.id)) {
    throw new Error("Invalid ExtensionViewDocument: id must be a non-empty string.");
  }
  if (!isArrayValue(doc.nodes)) {
    throw new Error(`Invalid ExtensionViewDocument "${doc.id}": nodes must be an array.`);
  }
  for (const node of doc.nodes) {
    validateNode(node, 1, doc.id);
  }
}
