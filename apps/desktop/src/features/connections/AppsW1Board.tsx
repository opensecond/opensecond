import type { ReactNode } from "react";
import { CAST_WASH, CastTile as CoreCastTile, Icon, LogoTile, Switch, cn, useTheme } from "@/design-system/index.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { markForConnector } from "./connectorMarks.ts";

/** One app in a Space card: its mark, its name and the account or what it reaches. */
export interface W1SpaceApp {
  key: string;
  connector: string;
  title: string;
  detail: string;
  onClick?: () => void;
}

export interface W1SpaceCardModel {
  id: number;
  name: string;
  subtitle: string;
  apps: readonly W1SpaceApp[];
  onAddApp?: () => void;
  /** Opens the space's own page (Apps › Spaces › name). */
  onOpen?: () => void;
}

/** One account of an app used in several Spaces, in the order teammates try them. */
export interface W1AccountRow {
  key: string;
  account: string;
  space: string;
  note: string;
}

export interface W1MultiAccountModel {
  connector: string;
  title: string;
  accounts: readonly W1AccountRow[];
  keptApart: boolean;
  keptApartDetail: string;
  onKeptApartChange: (next: boolean) => void;
  onAddAccount?: () => void;
  /** Opens Apps › Accounts. */
  onOpen?: () => void;
}

export interface W1MemoryShareModel {
  shared: boolean;
  onSharedChange: (next: boolean) => void;
  onSeeMemory?: () => void;
}

/** The pill segmented switch of the W1 Apps bar: Yours / Browse, By space / By app. */
export function W1Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
  testId,
}: {
  label: string;
  value: T;
  options: readonly { id: T; label: ReactNode }[];
  onChange: (next: T) => void;
  testId?: string;
}) {
  return (
    <div
      role="tablist"
      aria-label={label}
      data-testid={testId}
      className="flex h-[38px] shrink-0 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-[3px]"
    >
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={value === o.id}
          data-testid={testId ? `${testId}-${o.id}` : undefined}
          onClick={() => onChange(o.id)}
          className={cn(
            "rounded-full px-4 text-body transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            value === o.id
              ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border)]"
              : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

function AppMark({ connector }: { connector: string }) {
  const mark = markForConnector(connector);
  return (
    <LogoTile
      src={mark.logo}
      mono={mark.mono}
      size="md"
      className="rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
    >
      <Icon name={mark.icon ?? "plug"} className="h-[18px] w-[18px]" />
    </LogoTile>
  );
}

/** The six dots that say a row can be dragged into a new order. */
function GripMark() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" fill="currentColor">
      {[4.5, 8, 11.5].map((y) => (
        <g key={y}>
          <circle cx={6} cy={y} r={1.1} />
          <circle cx={10} cy={y} r={1.1} />
        </g>
      ))}
    </svg>
  );
}

const CARD = "rounded-[18px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] px-5 py-[18px]";
const LINK = "shrink-0 text-list font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]";

/** A Space with the apps its teammates can reach, two to a row. */
export function W1SpaceCard({ card }: { card: W1SpaceCardModel }) {
  return (
    <section data-testid={`w1-space-card-${card.id}`} className={CARD}>
      <div className="flex items-center gap-3">
        <span className="grid h-[38px] w-[38px] shrink-0 place-items-center rounded-[11px] bg-[var(--eh-selected-bg)] text-list font-semibold text-[var(--eh-text-muted)]">
          {card.name.trim().charAt(0).toUpperCase() || "S"}
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-section-title leading-[1.35] font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
            {card.onOpen ? (
              <button type="button" data-testid={`w1-space-open-${card.id}`} className="hover:underline" onClick={card.onOpen}>
                {card.name}
              </button>
            ) : (
              card.name
            )}
          </h2>
          <p className="truncate text-list leading-[1.4] text-[var(--eh-text-faint)]">{card.subtitle}</p>
        </div>
        {card.onAddApp && (
          <button type="button" className={LINK} onClick={card.onAddApp}>
            + Add app
          </button>
        )}
      </div>
      {card.apps.length === 0 ? (
        <p className="mt-4 text-list text-[var(--eh-text-faint)]">No apps in this space yet.</p>
      ) : (
        <div className="mt-4 grid grid-cols-2 gap-x-5 gap-y-2">
          {card.apps.map((app) => {
            const body = (
              <>
                <AppMark connector={app.connector} />
                <span className="min-w-0">
                  <span className="block truncate text-body leading-[1.35] font-medium text-[var(--eh-text)]">{app.title}</span>
                  <span className="block truncate text-caption leading-[1.35] text-[var(--eh-text-faint)]">{app.detail}</span>
                </span>
              </>
            );
            return app.onClick ? (
              <button
                key={app.key}
                type="button"
                data-testid={`w1-space-app-${card.id}-${app.key}`}
                onClick={app.onClick}
                className="flex h-[50px] min-w-0 items-center gap-3 rounded-[12px] text-left transition-colors hover:bg-[var(--eh-nav-hover)]"
              >
                {body}
              </button>
            ) : (
              <div key={app.key} data-testid={`w1-space-app-${card.id}-${app.key}`} className="flex h-[50px] min-w-0 items-center gap-3">
                {body}
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

/** An app connected from several accounts: the order teammates try them, and whether the Spaces stay apart. */
export function W1MultiAccountCard({ model }: { model: W1MultiAccountModel }) {
  return (
    <section data-testid={`w1-multi-account-${model.connector}`} className={CARD}>
      <div className="flex items-center gap-3">
        <AppMark connector={model.connector} />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-section-title leading-[1.35] font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
            {model.onOpen ? (
              <button type="button" data-testid="w1-multi-account-open" className="hover:underline" onClick={model.onOpen}>
                {model.title}
              </button>
            ) : (
              model.title
            )}
          </h2>
          <p className="text-list leading-[1.4] text-[var(--eh-text-faint)]">
            {model.accounts.length} {model.accounts.length === 1 ? "account" : "accounts"}
          </p>
        </div>
        {model.onAddAccount && (
          <button type="button" className={LINK} onClick={model.onAddAccount}>
            + Add account
          </button>
        )}
      </div>
      <ol className="mt-3.5">
        {model.accounts.map((row, i) => (
          <li key={row.key} className="flex items-center gap-[11px] border-t border-[var(--eh-border-subtle)] py-[11px]">
            <GripMark />
            <span className="grid h-[22px] w-[22px] shrink-0 place-items-center rounded-full bg-[var(--eh-selected-bg)] text-caption font-semibold text-[var(--eh-text)]">
              {i + 1}
            </span>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-body leading-[1.4] font-medium text-[var(--eh-text)]">{row.account}</span>
              <span className="block truncate text-caption leading-[1.4] text-[var(--eh-text-faint)]">{row.space}</span>
            </span>
            <span className="shrink-0 text-caption text-[var(--eh-text-muted)]">{row.note}</span>
          </li>
        ))}
      </ol>
      <div className="flex items-start gap-3.5 border-t border-[var(--eh-border-subtle)] pt-3.5">
        <div className="min-w-0 flex-1">
          <b className="block text-body font-semibold text-[var(--eh-text)]">Kept apart</b>
          <p className="mt-0.5 text-list leading-[1.5] text-[var(--eh-text-muted)]">{model.keptApartDetail}</p>
        </div>
        <Switch aria-label="Kept apart" checked={model.keptApart} onCheckedChange={model.onKeptApartChange} />
      </div>
    </section>
  );
}

/** A teammate's face on its soft tile, in the cast's own wash for Morning or Evening. */
export function CastTile({ role, size = 36 }: { role: "guard" | "lead" | "coder" | "scout" | "everyday"; size?: number }) {
  const { scheme } = useTheme();
  const agentsRuntime = useAgentsRuntime();
  const wash = CAST_WASH[scheme === "dark" ? "evening" : "morning"][role];
  return (
    <span
      aria-hidden="true"
      className="grid shrink-0 place-items-center overflow-hidden rounded-[11px]"
      style={{ width: size, height: size, background: wash }}
    >
      {agentsRuntime ? (
        <agentsRuntime.TeammateAvatar role={role} size={Math.round(size * 0.78)} decorative />
      ) : (
        <CoreCastTile role={role} size={size} radius={11} decorative />
      )}
    </span>
  );
}

/** Whether apps outside OpenSecond may read its memory, with Guard watching over it. */
export function W1MemoryShareCard({ model }: { model: W1MemoryShareModel }) {
  return (
    <section data-testid="w1-memory-share" className={CARD}>
      <div className="flex items-start gap-3.5">
        <div className="min-w-0 flex-1">
          <b className="block text-body font-semibold text-[var(--eh-text)]">Share memory with other apps</b>
          <p className="mt-0.5 text-list leading-[1.5] text-[var(--eh-text-muted)]">
            Lets apps outside OpenSecond read what it remembers about you. Off unless you turn it on.
          </p>
        </div>
        <Switch aria-label="Share memory with other apps" checked={model.shared} onCheckedChange={model.onSharedChange} />
      </div>
      <div className="mt-4 flex items-center gap-3 border-t border-[var(--eh-border-subtle)] pt-3.5 text-list leading-[1.45] text-[var(--eh-text-muted)]">
        <CastTile role="guard" />
        <span>
          {model.shared
            ? "Guard is watching. Apps you allow can read what it remembers."
            : "Guard is on it. No outside app can read your memory right now."}
        </span>
      </div>
      {model.onSeeMemory && (
        <button type="button" className={cn(LINK, "mt-3.5")} onClick={model.onSeeMemory}>
          See what it remembers →
        </button>
      )}
    </section>
  );
}

/** W1.6: the Spaces on the left, what spans them on the right. */
export function AppsW1Board({
  spaces,
  multiAccount,
  memoryShare,
}: {
  spaces: readonly W1SpaceCardModel[];
  multiAccount?: W1MultiAccountModel | null;
  memoryShare?: W1MemoryShareModel | null;
}) {
  return (
    <div data-testid="apps-w1-board" className="grid grid-cols-[minmax(0,1fr)_400px] gap-5 px-8 py-5">
      <div className="grid content-start gap-3.5">
        {spaces.map((card) => (
          <W1SpaceCard key={card.id} card={card} />
        ))}
      </div>
      <div className="grid content-start gap-3.5">
        {multiAccount && <W1MultiAccountCard model={multiAccount} />}
        {memoryShare && <W1MemoryShareCard model={memoryShare} />}
      </div>
    </div>
  );
}
