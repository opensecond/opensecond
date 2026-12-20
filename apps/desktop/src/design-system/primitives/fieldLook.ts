/**
 * The shared field look for Input, Textarea and the Select trigger: r9, a recessed fill and
 * inset shade, a hairline, and focus shown as a heavier border edge (never a glow ring).
 */
export const FIELD_FRAME =
  "rounded-[var(--eh-radius-field)] border bg-[var(--eh-input-bg)] text-[var(--eh-text)] eh-recessed transition-[border-color,background-color] duration-120";

/** Resting and focus edges for a frame that wraps the real control (`focus-within`). */
export const FIELD_EDGE_WITHIN =
  "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)] focus-within:border-[var(--eh-border-heavy)]";

/** Resting and focus edges for a frame that is the control itself (`focus`). */
export const FIELD_EDGE_SELF =
  "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)] focus:border-[var(--eh-border-heavy)] focus-visible:border-[var(--eh-border-heavy)]";

/** The error edge. */
export const FIELD_EDGE_ERROR = "border-[var(--eh-danger)]";

/** Field labels and helper lines. */
export const FIELD_LABEL = "text-caption font-medium text-[var(--eh-text)]";
export const FIELD_HINT = "text-caption text-[var(--eh-text-muted)]";
export const FIELD_ERROR_TEXT = "text-caption text-[var(--eh-danger-text)]";

/** Plane 3, the shared floating overlay look: r12 popover ground, heavy hairline, the deepest ambient lift. */
export const OVERLAY_SURFACE =
  "eh-overlay-surface rounded-[var(--eh-radius-card)] border border-[var(--eh-border-heavy)] bg-[var(--eh-surface-popover)] text-[var(--eh-text)] eh-plane-3";

/** The canvas modal: card ground, line-2 hairline, r20 and a deep drop shadow. */
export const DIALOG_SURFACE =
  "eh-overlay-surface rounded-[20px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] text-[var(--eh-text)] shadow-[0_30px_80px_rgba(0,0,0,0.5)]";

/** A menu or option row: r9, flat hover tint. */
export const MENU_ITEM = "rounded-[var(--eh-radius-field)] px-2.5 py-1.5 text-list transition-colors";
