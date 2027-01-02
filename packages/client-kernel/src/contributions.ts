/** Well-known contribution point for plugins providing alternate room view bodies and mode toggles. */
export const CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES = "roomViewOverrides" as const;

/** Well-known contribution point for plugins decorating teammate or room avatars with status rings, badges, or popovers. */
export const CONTRIBUTION_POINT_AVATAR_DECORATORS = "avatarDecorators" as const;

/** Well-known contribution point for plugins attaching inline footers or event rows to chat messages. */
export const CONTRIBUTION_POINT_MESSAGE_DECORATORS = "messageDecorators" as const;

/** Well-known contribution point for plugins supplying mentionable items and chips to a message composer. */
export const CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS = "composerMentionProviders" as const;

/** Well-known contribution point for plugins rendering contextual actions, badges, or controls inside a room header. */
export const CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS = "roomHeaderExtensions" as const;

/** Well-known contribution point for plugins contributing panels to a room inspector or detail drawer. */
export const CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS = "roomInspectorPanels" as const;

/** Domain-neutral mode selector item for a room view override (for example, Chat vs Board). */
export interface RoomViewModeOption {
  readonly id: string;
  readonly label: string;
  readonly icon?: string;
}

/**
 * Domain-neutral contribution allowing an extension to supply an alternate room body and optional
 * mode toggle for rooms matched by `matches(context)`.
 */
export interface RoomViewOverrideContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  readonly defaultMode?: string;
  readonly modes?: readonly RoomViewModeOption[];
  matches(context: TContext): boolean;
  renderBody(context: TContext, mode: string): TOutput;
  renderHeaderToggle?(context: TContext, mode: string, onChangeMode: (nextMode: string) => void): TOutput;
}

/** Semantic tone for an avatar decorator status indicator. */
export type AvatarDecoratorTone = "neutral" | "accent" | "success" | "warn" | "danger";

/** Lightweight status summary emitted by an avatar decorator for rings and count pills. */
export interface AvatarDecoratorBadge {
  readonly count?: number;
  readonly label?: string;
  readonly tone?: AvatarDecoratorTone;
  readonly active?: boolean;
}

/**
 * Domain-neutral contribution allowing an extension to decorate a teammate or room row avatar
 * with status rings, counters, and an interactive popover or sheet.
 */
export interface AvatarDecoratorContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  matches(context: TContext): boolean;
  getBadge?(context: TContext): AvatarDecoratorBadge | null;
  renderRing?(context: TContext): TOutput;
  renderPopover?(context: TContext): TOutput;
}

/**
 * Domain-neutral contribution allowing an extension to render inline message footers or compact
 * event rows alongside the core message stream.
 */
export interface MessageDecoratorContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  matches(context: TContext): boolean;
  renderFooter?(context: TContext): TOutput;
  renderRow?(context: TContext): TOutput;
}

/** Domain-neutral mentionable item returned by a composer mention provider. */
export interface ComposerMentionItem {
  readonly id: string;
  readonly label: string;
  readonly handle: string;
  readonly subtitle?: string;
  readonly badge?: string;
  readonly meta?: Readonly<Record<string, unknown>>;
}

/**
 * Domain-neutral contribution allowing an extension to supply mention candidates, chips, and
 * optional quick-create affordances for a message composer.
 */
export interface ComposerMentionProviderContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  readonly trigger?: string;
  readonly priority?: number;
  matches(context: TContext): boolean;
  getItems(context: TContext, query: string): readonly ComposerMentionItem[];
  renderChip?(item: ComposerMentionItem, context: TContext): TOutput;
  renderQuickCreate?(context: TContext, query: string): TOutput;
}

/**
 * Domain-neutral contribution allowing an extension to render extra controls, badges, or metadata
 * inside a room header for rooms matched by `matches(context)`.
 */
export interface RoomHeaderExtensionContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  readonly priority?: number;
  matches(context: TContext): boolean;
  render(context: TContext): TOutput;
}

/**
 * Domain-neutral contribution allowing an extension to register a panel inside a room inspector or
 * detail drawer for rooms matched by `matches(context)`.
 */
export interface RoomInspectorPanelContribution<TContext = unknown, TOutput = unknown> {
  readonly id: string;
  readonly title: string;
  readonly priority?: number;
  matches(context: TContext): boolean;
  render(context: TContext): TOutput;
}

function normalizeRoutePath(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed === "") return "";
  const withoutScheme = trimmed.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "");
  const withoutQuery = withoutScheme.split(/[?#]/, 1)[0] ?? "";
  return withoutQuery.replace(/^\/+|\/+$/g, "");
}

/**
 * Matches a deep-link path or scheme URI against a route alias pattern such as `"item/:id"` or
 * `"section/overview"`. Returns extracted URL-decoded parameter values or `null` when unmatched.
 */
export function matchRouteAliasPattern(pattern: string, candidate: string): Record<string, string> | null {
  const normPattern = normalizeRoutePath(pattern);
  const normCandidate = normalizeRoutePath(candidate);
  if (normPattern === "" || normCandidate === "") {
    return null;
  }
  const patSegs = normPattern.split("/");
  const candSegs = normCandidate.split("/");
  if (patSegs.length !== candSegs.length) {
    return null;
  }
  const params: Record<string, string> = {};
  for (let i = 0; i < patSegs.length; i += 1) {
    const p = patSegs[i];
    const c = candSegs[i];
    if (p === undefined || c === undefined) return null;
    if (p.startsWith(":") && p.length > 1) {
      const key = p.slice(1);
      try {
        params[key] = decodeURIComponent(c);
      } catch {
        params[key] = c;
      }
      continue;
    }
    if (p.toLowerCase() !== c.toLowerCase()) {
      return null;
    }
  }
  return params;
}
