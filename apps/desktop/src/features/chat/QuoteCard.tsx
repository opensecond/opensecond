import type { ReactNode, Ref } from "react";
import { Icon, IconButton, cn } from "@/design-system/index.ts";

export interface QuoteCardProps {
  text: string;
  surface: "composer" | "user-bubble" | "assistant";
  testId?: string;
  onRemove?: () => void;
  removeLabel?: string;
  onClick?: () => void;
  ariaLabel?: string;
  /** The person's comment on this quote, shown under the excerpt (a sent bubble). */
  comment?: string | null;
  /** Makes the comment editable in place (the composer tray); the card's Reply pill becomes its input. */
  onCommentChange?: (comment: string) => void;
  /** Full-width card that grows with its comment: a sent bubble whose quotes carry comments. */
  wide?: boolean;
}

const SURFACE_CLASS: Record<QuoteCardProps["surface"], string> = {
  composer: "bg-[var(--eh-quote-card-bg)] h-[104px] w-[200px]",
  "user-bubble": "bg-[var(--eh-quote-bubble-bg)] h-[96px] w-[164px]",
  assistant: "bg-[var(--eh-quote-surface-bg)] h-[96px] w-[164px]",
};

/** A quiet one-line field with an action beside it: a quote's comment in the tray, the reply in the selection popover. */
export function QuoteField({
  label,
  placeholder,
  value,
  onChange,
  inputRef,
  children,
}: {
  label: string;
  placeholder: string;
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  children?: ReactNode;
}) {
  return (
    <span className="flex min-w-0 items-center gap-1">
      <input
        ref={inputRef}
        aria-label={label}
        placeholder={placeholder}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="min-w-0 flex-1 bg-transparent text-caption text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
      />
      {children}
    </span>
  );
}

/** The quoted words behind a slim vertical bar, clamped to two or three lines. */
export function QuoteExcerpt({ text, lines, padded }: { text: string; lines: 2 | 3; padded?: boolean }) {
  return (
    <div className={cn("flex min-h-0 items-start gap-2", padded && "pr-3")}>
      <span
        aria-hidden="true"
        className="my-[2px] min-h-[14px] w-[2.5px] shrink-0 self-stretch rounded-full bg-[var(--eh-quote-bar)] transition-colors duration-150 group-hover/quote:bg-[var(--eh-text)]/75"
      />
      <p
        className={cn(
          "min-w-0 flex-1 break-words text-caption leading-[1.38] text-[var(--eh-text-muted)]",
          lines === 2 ? "line-clamp-2" : "line-clamp-3",
        )}
      >
        {text}
      </p>
    </div>
  );
}

/** Compact quote card with vertical bar and clamped excerpt; below it a Reply pill, the person's comment, or its input. */
export function QuoteCard({
  text,
  surface,
  testId,
  onRemove,
  removeLabel,
  onClick,
  ariaLabel,
  comment,
  onCommentChange,
  wide,
}: QuoteCardProps) {
  const cardClass = cn(
    "group/quote relative flex shrink-0 flex-col justify-between gap-2 rounded-[12px] border border-[var(--eh-border)] p-2.5 text-left transition-colors duration-150 hover:border-[var(--eh-border-heavy)]",
    SURFACE_CLASS[surface],
    wide && "h-auto w-full",
  );
  const foot = onCommentChange ? (
    <QuoteField label="Comment on this quote" placeholder="Add a comment" value={comment ?? ""} onChange={onCommentChange}>
      {comment && (
        <IconButton size="sm" aria-label="Clear comment" onClick={() => onCommentChange("")} icon={<Icon name="x" className="h-3 w-3" />} />
      )}
    </QuoteField>
  ) : comment ? (
    <p className="min-w-0 break-words text-caption text-[var(--eh-text)]">{comment}</p>
  ) : wide ? null : (
    <span
      data-testid="quote-card-pill"
      className="inline-flex self-start rounded-full bg-[var(--eh-quote-pill-bg)] px-2.5 py-1 text-micro font-medium leading-none text-[var(--eh-text-muted)]"
    >
      Reply
    </span>
  );

  const body = (
    <>
      <QuoteExcerpt text={text} lines={onCommentChange || wide ? 2 : 3} padded={Boolean(onRemove)} />
      {foot}
    </>
  );

  if (onClick) {
    return (
      <button
        type="button"
        data-testid={testId}
        aria-label={ariaLabel}
        onClick={onClick}
        className={cn(cardClass, "cursor-pointer active:scale-[0.99]")}
      >
        {body}
      </button>
    );
  }

  return (
    <div data-testid={testId} className={cardClass}>
      {body}
      {onRemove && (
        <button
          type="button"
          aria-label={removeLabel ?? "Clear reply quote"}
          onClick={onRemove}
          className="absolute top-1.5 right-1.5 inline-flex h-5 w-5 items-center justify-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-popover)]/95 text-[var(--eh-text-muted)] opacity-0 shadow-[var(--eh-shadow-xs)] transition-all duration-150 group-hover/quote:opacity-100 group-focus-within/quote:opacity-100 hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)] focus-visible:opacity-100"
        >
          <Icon name="x" weight="bold" className="h-2.5 w-2.5" aria-hidden="true" />
        </button>
      )}
    </div>
  );
}
