import type { ButtonHTMLAttributes, CSSProperties, ReactNode } from "react";
import { Icon } from "../primitives/Icon.tsx";
import { cn } from "../utils/cn.ts";
import "./warm.css";

/**
 * The warm page kit (W3–W8): the few parts every Work, Tasks, Tools, Settings and Apps page is drawn from. The look lives
 * in `warm.css` (W1 tokens and type roles only); these components add the semantics, so a tab is a tab and a switch a
 * switch. Import it from a lazily loaded page so its CSS stays out of the first paint.
 */

/** A page drawn with the kit: fills the panel under (or with) its own 60px header. */
export function WarmPage({
  children,
  className,
  testId,
  look,
}: {
  children: ReactNode;
  className?: string;
  testId?: string;
  /** Which frame it draws (`data-look`), for tests and screenshots. */
  look?: string;
}) {
  return (
    <div data-testid={testId} data-look={look} className={cn("wk", className)}>
      {children}
    </div>
  );
}

export interface WarmTabOption<T extends string> {
  id: T;
  label: ReactNode;
  /** A quiet count after the label ("Today 5"). */
  count?: number;
  testId?: string;
}

/** The header's pill tabs (Goals | People | Review | Memory). */
export function WarmTabs<T extends string>({
  label,
  value,
  options,
  onChange,
  testId,
  className,
}: {
  label: string;
  value: T | null;
  options: readonly WarmTabOption<T>[];
  onChange: (next: T) => void;
  testId?: string;
  className?: string;
}) {
  return (
    <div role="tablist" aria-label={label} data-testid={testId} className={cn("wk-tabs", className)}>
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={value === o.id}
          data-testid={o.testId ?? (testId ? `${testId}-${o.id}` : undefined)}
          className="wk-tb"
          onClick={() => onChange(o.id)}
        >
          {o.label}
          {o.count !== undefined && <span>{o.count}</span>}
        </button>
      ))}
    </div>
  );
}

/** The in-page segmented switch (Today | This week). */
export function WarmSeg<T extends string>({
  label,
  value,
  options,
  onChange,
  testId,
  className,
}: {
  label: string;
  value: T;
  options: readonly WarmTabOption<T>[];
  onChange: (next: T) => void;
  testId?: string;
  className?: string;
}) {
  return (
    <div role="tablist" aria-label={label} data-testid={testId} className={cn("wk-seg", className)}>
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={value === o.id}
          data-testid={o.testId ?? (testId ? `${testId}-${o.id}` : undefined)}
          onClick={() => onChange(o.id)}
        >
          {o.label}
          {o.count !== undefined && <span className="wk-ft"> {o.count}</span>}
        </button>
      ))}
    </div>
  );
}

export type WarmButtonTone = "default" | "sun" | "ink" | "quiet";

export interface WarmButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type"> {
  tone?: WarmButtonTone;
  size?: "sm" | "md" | "lg";
  icon?: ReactNode;
  /** Trailing icon (an arrow on "Install and continue"). */
  trail?: ReactNode;
  block?: boolean;
  type?: "button" | "submit";
}

/** The pill button: outlined by default, the sun for "yes", ink for the one heavy action, quiet for "Not now". */
export function WarmButton({
  tone = "default",
  size = "md",
  icon,
  trail,
  block,
  type = "button",
  className,
  children,
  ...rest
}: WarmButtonProps) {
  return (
    <button
      type={type}
      {...rest}
      className={cn(
        "wk-btn",
        tone === "sun" && "sun",
        tone === "ink" && "ink",
        tone === "quiet" && "q",
        size === "sm" && "sm",
        size === "lg" && "lg",
        block && "blk",
        className,
      )}
    >
      {icon}
      {children}
      {trail}
    </button>
  );
}

/** The ink switch. */
export function WarmSwitch({
  checked,
  onChange,
  label,
  testId,
  disabled,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  testId?: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      data-testid={testId}
      disabled={disabled}
      className="wk-sw"
      onClick={() => onChange(!checked)}
    />
  );
}

export interface WarmSelectOption<T extends string> {
  value: T;
  label: string;
}

/** A quiet pill select ("Ask me ⌄"): the native control, so the keyboard and screen readers work as everywhere. */
export function WarmSelect<T extends string>({
  value,
  options,
  onChange,
  label,
  testId,
  disabled,
}: {
  value: T;
  options: readonly WarmSelectOption<T>[];
  onChange: (next: T) => void;
  label: string;
  testId?: string;
  disabled?: boolean;
}) {
  return (
    <span className="wk-sel">
      <select aria-label={label} data-testid={testId} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value as T)}>
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <Icon name="chevron-down" aria-hidden="true" className="h-3.5 w-3.5" />
    </span>
  );
}

export type WarmTagTone = "neutral" | "sun" | "ok";

/** A small rounded tag ("Drifting · 9 days quiet", "Running", "Default"). */
export function WarmTag({
  tone = "neutral",
  dot,
  strong,
  children,
  testId,
  className,
}: {
  tone?: WarmTagTone;
  dot?: boolean;
  strong?: boolean;
  children: ReactNode;
  testId?: string;
  className?: string;
}) {
  return (
    <span data-testid={testId} className={cn("wk-tg", tone === "sun" && "sun", tone === "ok" && "ok", strong && "strong", className)}>
      {dot && <WarmDot tone={tone === "neutral" ? "faint" : tone} />}
      {children}
    </span>
  );
}

/** A 7px status dot: the sun waits on you, green is fine, faint is quiet. */
export function WarmDot({ tone = "faint", ring, label }: { tone?: "faint" | "sun" | "ok"; ring?: boolean; label?: string }) {
  return (
    <span
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className={cn("wk-dot", tone === "sun" && "sun", tone === "ok" && "ok", ring && "ring")}
    />
  );
}

/** Small capitals over a group ("WHAT I REMEMBER"). */
export function WarmLabel({
  children,
  className,
  as: As = "h3",
}: {
  children: ReactNode;
  className?: string;
  as?: "h2" | "h3" | "h4" | "p";
}) {
  return <As className={cn("wk-lbl", className)}>{children}</As>;
}

/** One setting: what it is (and a line on what it does), its control on the right. */
export function WarmSettingRow({
  title,
  detail,
  control,
  lead,
  testId,
}: {
  title: ReactNode;
  detail?: ReactNode;
  control?: ReactNode;
  /** An icon or tile before the words. */
  lead?: ReactNode;
  testId?: string;
}) {
  return (
    <div className="wk-rw" data-testid={testId}>
      {lead}
      <div className="wk-rw-t">
        <b>{title}</b>
        {detail && <p>{detail}</p>}
      </div>
      {control}
    </div>
  );
}

/** A key and its value on a ruled line ("Uptime … 3 days"). */
export function WarmKv({ k, v, testId }: { k: ReactNode; v: ReactNode; testId?: string }) {
  return (
    <div className="wk-kv" data-testid={testId}>
      <span>{k}</span>
      <span>{v}</span>
    </div>
  );
}

/** A round (or square) tick: plan steps, to-dos, done items. */
export function WarmCheck({
  checked,
  onChange,
  label,
  square,
  testId,
}: {
  checked: boolean;
  onChange?: (next: boolean) => void;
  label: string;
  square?: boolean;
  testId?: string;
}) {
  const mark = checked ? <Icon name="check" aria-hidden="true" className="h-3 w-3" /> : null;
  if (!onChange) {
    return (
      <span
        role="img"
        aria-label={`${label}: ${checked ? "done" : "not done"}`}
        data-testid={testId}
        className={cn("wk-cbx", square && "sq", checked && "on")}
      >
        {mark}
      </span>
    );
  }
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      data-testid={testId}
      className={cn("wk-cbx", square && "sq")}
      onClick={() => onChange(!checked)}
    >
      {mark}
    </button>
  );
}

/** A choice card with its radio (Read only / Read and draft / …); a group of them sits in a `role="radiogroup"`. */
export function WarmOption({
  checked,
  onSelect,
  title,
  detail,
  lead,
  trail,
  children,
  testId,
  className,
  style,
}: {
  checked: boolean;
  onSelect: () => void;
  title: ReactNode;
  detail?: ReactNode;
  lead?: ReactNode;
  trail?: ReactNode;
  children?: ReactNode;
  testId?: string;
  className?: string;
  style?: CSSProperties;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      data-testid={testId}
      onClick={onSelect}
      className={cn("wk-opt", className)}
      style={style}
    >
      {lead ?? <span aria-hidden="true" className={cn("wk-radio mt-0.5", checked && "on")} />}
      <span className="min-w-0 flex-1">
        <b>{title}</b>
        {detail && <p>{detail}</p>}
        {children}
      </span>
      {trail}
    </button>
  );
}

/** A progress bar: ink by default, or a goal's own colour. */
export function WarmProgress({ value, color, label, thin }: { value: number; color?: string; label: string; thin?: boolean }) {
  const pct = Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(pct * 100)}
      className={cn("wk-pb", thin && "thin")}
    >
      <i style={{ width: `${pct * 100}%`, ...(color ? { background: color } : null) }} />
    </div>
  );
}

/** The search field the frames use in page bodies and headers. */
export function WarmSearchField({
  value,
  onChange,
  placeholder,
  label,
  testId,
  pill,
  trail,
  autoFocus,
}: {
  value: string;
  onChange: (next: string) => void;
  placeholder: string;
  label: string;
  testId?: string;
  pill?: boolean;
  trail?: ReactNode;
  autoFocus?: boolean;
}) {
  return (
    <label className={cn("wk-inp", pill && "pill")}>
      <Icon name="search" aria-hidden="true" className="h-4 w-4 shrink-0" />
      <input
        data-testid={testId}
        aria-label={label}
        value={value}
        placeholder={placeholder}
        autoFocus={autoFocus}
        onChange={(e) => onChange(e.target.value)}
      />
      {trail}
    </label>
  );
}
