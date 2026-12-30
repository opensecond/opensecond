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

function assertRequiredString(value: unknown, docId: string, context: string): void {
  if (typeof value !== "string") {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} must be a string.`);
  }
}

function assertOptionalString(value: unknown, docId: string, context: string): void {
  if (value !== undefined && typeof value !== "string") {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} must be a string when provided.`);
  }
}

function assertOptionalBoolean(value: unknown, docId: string, context: string): void {
  if (value !== undefined && typeof value !== "boolean") {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} must be a boolean when provided.`);
  }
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
  const candidate = action as {
    readonly id?: unknown;
    readonly label?: unknown;
    readonly variant?: unknown;
    readonly disabled?: unknown;
    readonly loading?: unknown;
  };
  if (!isNonEmptyString(candidate.id)) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action must have a non-empty id.`);
  }
  if (!isNonEmptyString(candidate.label)) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action "${candidate.id}" must have a non-empty label.`);
  }
  if (candidate.variant !== undefined && (typeof candidate.variant !== "string" || !VALID_ACTION_VARIANTS.has(candidate.variant))) {
    throw new Error(`Invalid ExtensionViewDocument "${docId}": ${context} action "${candidate.id}" has invalid variant.`);
  }
  assertOptionalBoolean(candidate.disabled, docId, `${context} action "${candidate.id}" disabled`);
  assertOptionalBoolean(candidate.loading, docId, `${context} action "${candidate.id}" loading`);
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
      assertOptionalString(node.id, docId, `section at depth ${depth} id`);
      assertRequiredString(node.title, docId, `section at depth ${depth} title`);
      assertOptionalString(node.subtitle, docId, `section at depth ${depth} subtitle`);
      assertOptionalString(node.badge, docId, `section at depth ${depth} badge`);
      assertOptionalBoolean(node.collapsible, docId, `section at depth ${depth} collapsible`);
      assertOptionalBoolean(node.defaultExpanded, docId, `section at depth ${depth} defaultExpanded`);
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
      assertOptionalString(node.id, docId, `kpi_grid at depth ${depth} id`);
      if (!isArrayValue(node.items)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": kpi_grid at depth ${depth} must have an items array.`);
      }
      for (const item of node.items) {
        if (typeof item !== "object" || item === null) {
          throw new Error(`Invalid ExtensionViewDocument "${docId}": kpi_grid item at depth ${depth} must be an object.`);
        }
        assertOptionalString(item.id, docId, `kpi_grid item at depth ${depth} id`);
        assertRequiredString(item.label, docId, `kpi_grid item at depth ${depth} label`);
        assertRequiredString(item.value, docId, `kpi_grid item at depth ${depth} value`);
        assertOptionalString(item.detail, docId, `kpi_grid item at depth ${depth} detail`);
        if (item.tone !== undefined) {
          validateTone(item.tone, docId, `kpi_grid item at depth ${depth}`);
        }
      }
      return;
    }
    case "metric_row": {
      assertOptionalString(node.id, docId, `metric_row at depth ${depth} id`);
      assertRequiredString(node.label, docId, `metric_row at depth ${depth} label`);
      assertRequiredString(node.value, docId, `metric_row at depth ${depth} value`);
      assertOptionalString(node.detail, docId, `metric_row at depth ${depth} detail`);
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
      assertRequiredString(node.label, docId, `toggle_row "${node.id}" label`);
      assertOptionalString(node.description, docId, `toggle_row "${node.id}" description`);
      if (typeof node.checked !== "boolean") {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": toggle_row "${node.id}" checked must be a boolean.`);
      }
      assertOptionalBoolean(node.disabled, docId, `toggle_row "${node.id}" disabled`);
      return;
    }
    case "list_row": {
      if (!isNonEmptyString(node.id)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": list_row at depth ${depth} must have a non-empty id.`);
      }
      assertRequiredString(node.title, docId, `list_row "${node.id}" title`);
      assertOptionalString(node.subtitle, docId, `list_row "${node.id}" subtitle`);
      assertOptionalString(node.badge, docId, `list_row "${node.id}" badge`);
      assertOptionalString(node.icon, docId, `list_row "${node.id}" icon`);
      if (node.actionId !== undefined && !isNonEmptyString(node.actionId)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": list_row "${node.id}" actionId must be non-empty when provided.`);
      }
      if (node.tone !== undefined) {
        validateTone(node.tone, docId, `list_row "${node.id}"`);
      }
      return;
    }
    case "action_row": {
      assertOptionalString(node.id, docId, `action_row at depth ${depth} id`);
      if (!isArrayValue(node.actions)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": action_row at depth ${depth} must have an actions array.`);
      }
      for (const action of node.actions) {
        validateAction(action, docId, `action_row at depth ${depth}`);
      }
      return;
    }
    case "notice": {
      assertOptionalString(node.id, docId, `notice at depth ${depth} id`);
      validateTone(node.tone, docId, `notice at depth ${depth}`);
      assertRequiredString(node.title, docId, `notice at depth ${depth} title`);
      assertOptionalString(node.body, docId, `notice at depth ${depth} body`);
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
      assertRequiredString(node.label, docId, `field "${node.id}" label`);
      if (typeof node.value !== "string" && typeof node.value !== "number") {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": field "${node.id}" value must be a string or number.`);
      }
      assertOptionalString(node.placeholder, docId, `field "${node.id}" placeholder`);
      assertOptionalBoolean(node.disabled, docId, `field "${node.id}" disabled`);
      if (typeof node.fieldKind !== "string" || !VALID_FIELD_KINDS.has(node.fieldKind)) {
        throw new Error(`Invalid ExtensionViewDocument "${docId}": field "${node.id}" has invalid fieldKind.`);
      }
      if (node.fieldKind === "select") {
        if (!Array.isArray(node.options) || node.options.length === 0) {
          throw new Error(`Invalid ExtensionViewDocument "${docId}": select field "${node.id}" must declare at least one option.`);
        }
        for (const opt of node.options as readonly unknown[]) {
          if (typeof opt !== "object" || opt === null) {
            throw new Error(`Invalid ExtensionViewDocument "${docId}": select field "${node.id}" option must be an object.`);
          }
          const option = opt as { readonly value?: unknown; readonly label?: unknown };
          assertRequiredString(option.value, docId, `select field "${node.id}" option value`);
          assertRequiredString(option.label, docId, `select field "${node.id}" option label`);
        }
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
  assertOptionalString(doc.title, doc.id, "title");
  assertOptionalString(doc.emptyText, doc.id, "emptyText");
  if (!isArrayValue(doc.nodes)) {
    throw new Error(`Invalid ExtensionViewDocument "${doc.id}": nodes must be an array.`);
  }
  for (const node of doc.nodes) {
    validateNode(node, 1, doc.id);
  }
}
