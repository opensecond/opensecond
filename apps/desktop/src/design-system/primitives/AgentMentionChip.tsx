import { type CSSProperties, type MouseEvent } from "react";
import {
  MENTION_AVATAR_COLORS,
  MENTION_CHIP_PALETTE,
  MENTION_TAG_COLORS,
  mentionPresenceColor,
  mentionTagColor,
  type MentionChipRole,
  type MentionPaletteEntry,
  type MentionPresence,
  type MentionToneTokens,
} from "../theme/mentionTokens.ts";
import { useTheme } from "../theme/ThemeProvider.tsx";
import { cn } from "../utils/cn.ts";
import { BotIconMark } from "./TeammateAvatar.tsx";
import { Tooltip } from "./Tooltip.tsx";

export {
  MENTION_CHIP_PALETTE,
  MENTION_TAG_COLORS,
  mentionTagColor,
  type MentionChipRole,
  type MentionPaletteEntry,
  type MentionPresence,
  type MentionToneTokens,
};
export type MentionChipSize = "inline" | "composer" | "header";

const PRESENCE_LABEL: Readonly<Record<MentionPresence, string>> = {
  online: "online",
  busy: "busy",
  waiting: "waiting for you",
};

/** Two-letter uppercase initials for human mention monograms (`Alex Chen` → `AC`, `Alex` → `AL`). */
export function initialsOf(name: string): string {
  const clean = name.trim().replace(/^@/, "");
  const parts = clean.split(/[\s._-]+/).filter(Boolean);
  if (parts.length >= 2) {
    return `${parts[0]![0] ?? ""}${parts[1]![0] ?? ""}`.toUpperCase();
  }
  const letters = Array.from(clean);
  if (letters.length >= 2) return `${letters[0]}${letters[1]}`.toUpperCase();
  return (letters[0] ?? "?").toUpperCase();
}

export interface MentionAvatarProps {
  role: MentionChipRole;
  name: string;
  size?: number;
  presence?: MentionPresence;
  cutoutColor?: string;
}

/** 16px (or 20px in typeahead) Eclipse-Cut cast avatar or warm-stone human monogram with optional presence dot. */
export function MentionAvatar({ role, name, size = 16, presence, cutoutColor }: MentionAvatarProps) {
  const { scheme } = useTheme();
  const palette = MENTION_CHIP_PALETTE[role];
  const avatarColors = MENTION_AVATAR_COLORS[scheme];
  const ring = cutoutColor ?? avatarColors.ring;

  return (
    <span
      aria-hidden="true"
      data-slot="mention-avatar"
      data-role={role}
      style={{ width: size, height: size }}
      className="relative inline-flex shrink-0 items-center justify-center rounded-full"
    >
      {role === "human" ? (
        <span
          style={{
            width: size,
            height: size,
            backgroundColor: avatarColors.humanBg,
            color: avatarColors.humanInk,
            fontSize: Math.max(7, Math.round(size * 0.44)),
          }}
          className="inline-flex items-center justify-center rounded-full font-semibold leading-none tracking-[-0.02em]"
        >
          {initialsOf(name)}
        </span>
      ) : (
        <span
          style={{
            width: size,
            height: size,
            backgroundColor: scheme === "dark" ? palette.dark.fill : palette.light.fill,
          }}
          className="inline-flex items-center justify-center overflow-hidden rounded-full"
        >
          <BotIconMark role={role} size={Math.max(12, Math.round(size * 0.94))} />
        </span>
      )}
      {presence && (
        <span
          data-slot="mention-presence"
          data-presence={presence}
          style={{
            backgroundColor: mentionPresenceColor(presence, scheme),
            boxShadow: `0 0 0 1.5px ${ring}`,
          }}
          className={cn(
            "absolute -right-[1px] -bottom-[1px] h-[6px] w-[6px] rounded-full",
            presence === "busy" && "eh-mention-presence-busy",
          )}
        />
      )}
    </span>
  );
}

export interface AgentMentionChipProps {
  name: string;
  role?: MentionChipRole;
  size?: MentionChipSize;
  presence?: MentionPresence;
  selected?: boolean;
  onUserBubble?: boolean;
  tooltip?: string;
  onClick?: (e: MouseEvent<HTMLSpanElement | HTMLButtonElement>) => void;
  onRemove?: () => void;
  "aria-expanded"?: boolean;
  "aria-controls"?: string;
  "data-testid"?: string;
  className?: string;
}

const SIZE_CLASSES: Readonly<Record<MentionChipSize, string>> = {
  inline: "h-[22px] pl-[3px] pr-[7px] gap-[4px] text-[0.94em] font-semibold leading-none tracking-[-0.01em] align-middle",
  composer: "h-[26px] pl-[4px] pr-[6px] gap-[5px] text-list font-medium leading-none tracking-[-0.01em]",
  header: "h-[28px] pl-[5px] pr-[9px] gap-[6px] text-list font-semibold leading-none tracking-[-0.01em]",
};

/**
 * Unified Warm Agent Mention Chip (no redundant `@` icon): 16px Eclipse-Cut cast avatar (or human monogram),
 * WCAG AA accent-tinted pill, optional presence dot, composing `×` remove & armed-selection state, and
 * GPU-composited hover/press feedback.
 */
export function AgentMentionChip({
  name,
  role = "lead",
  size = "inline",
  presence,
  selected = false,
  onUserBubble = false,
  tooltip,
  onClick,
  onRemove,
  "aria-expanded": ariaExpanded,
  "aria-controls": ariaControls,
  "data-testid": testId = "mention-chip",
  className,
}: AgentMentionChipProps) {
  const { scheme } = useTheme();
  const displayName = name.trim().replace(/^@/, "");
  const entry = MENTION_CHIP_PALETTE[role];
  const tone = scheme === "dark" ? entry.dark : entry.light;
  const bg = onUserBubble ? tone.userFill : tone.fill;
  const border = selected || size === "composer" ? tone.borderStrong : tone.border;

  const style = {
    "--chip-bg": bg,
    "--chip-bg-hover": tone.hoverFill,
    "--chip-border": border,
    "--chip-border-hover": tone.borderStrong,
    "--chip-ink": tone.ink,
  } as CSSProperties;

  const label = presence
    ? onClick
      ? `Open ${displayName} profile, ${PRESENCE_LABEL[presence]}`
      : `${displayName}, ${PRESENCE_LABEL[presence]}`
    : onClick
      ? `Open ${displayName} profile`
      : `@${displayName}`;

  const interactive = Boolean(onClick);
  const chipBody = (
    <>
      <MentionAvatar role={role} name={displayName} size={16} presence={presence} />
      <span className="whitespace-nowrap">@{displayName}</span>
      {onRemove && (
        <button
          type="button"
          aria-label={`Remove @${displayName}`}
          data-testid="composer-mention-chip-remove"
          onClick={(e) => {
            e.stopPropagation();
            onRemove();
          }}
          className="ml-0.5 inline-flex h-[14px] w-[14px] shrink-0 items-center justify-center rounded-full opacity-65 transition-opacity duration-[90ms] hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-current"
        >
          <svg viewBox="0 0 12 12" className="h-[9px] w-[9px]" fill="none" aria-hidden="true">
            <path d="M3 3l6 6M9 3l-6 6" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
          </svg>
        </button>
      )}
    </>
  );

  const sharedClass = cn(
    "eh-mention-chip inline-flex shrink-0 select-none items-center rounded-full border whitespace-nowrap",
    SIZE_CLASSES[size],
    size === "composer" && "eh-mention-chip-enter",
    selected && "ring-1 ring-[var(--chip-border-hover)]",
    interactive && "cursor-pointer",
    className,
  );

  const node = interactive ? (
    <button
      type="button"
      data-testid={testId}
      data-role={role}
      data-size={size}
      data-presence={presence}
      data-selected={selected ? "true" : undefined}
      aria-label={label}
      aria-expanded={ariaExpanded}
      aria-controls={ariaControls}
      style={style}
      onClick={onClick}
      className={sharedClass}
    >
      {chipBody}
    </button>
  ) : (
    <span
      data-testid={testId}
      data-role={role}
      data-size={size}
      data-presence={presence}
      data-selected={selected ? "true" : undefined}
      aria-label={presence ? label : undefined}
      style={style}
      className={sharedClass}
    >
      {chipBody}
    </span>
  );

  if (tooltip) {
    return (
      <Tooltip content={tooltip} delayMs={350}>
        {node}
      </Tooltip>
    );
  }
  return node;
}
