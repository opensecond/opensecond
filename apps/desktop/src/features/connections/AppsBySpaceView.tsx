import { Button, Icon, LogoTile } from "@/design-system/index.ts";
import { LocalOnlyBadge } from "@/features/privacy/LocalOnly.tsx";
import { connectionSourceKeys } from "@/features/privacy/intakePrivacy.ts";
import { useIntakePrivacy } from "@/features/privacy/useIntakePrivacy.ts";
import { markForConnector } from "./connectorMarks.ts";

export interface SpaceCardAccount {
  key: string;
  connector: string;
  title: string;
  detail: string;
  statusLabel: string;
  /** The account the server knows it by, for the local-only check (`connector:account`). */
  account?: string | null;
  onClick?: () => void;
}

export interface SpaceCardModel {
  id: number;
  name: string;
  subtitle: string;
  accounts: SpaceCardAccount[];
  projects: string[];
  onEdit: () => void;
}

export interface AppsBySpaceViewProps {
  cards: readonly SpaceCardModel[];
}

/**
 * Apps by Space: one W1 card per Space, its letter tile, the accounts its teammates can reach and its projects.
 */
export function AppsBySpaceView({ cards }: AppsBySpaceViewProps) {
  const privacy = useIntakePrivacy();
  if (cards.length === 0) {
    return (
      <div
        data-testid="apps-by-space-empty"
        className="mt-5 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-6 text-list text-[var(--eh-text-muted)]"
      >
        No spaces yet. Use <b className="font-semibold text-[var(--eh-text)]">+ New space</b> to separate home, work, or side projects.
      </div>
    );
  }

  return (
    <div data-testid="apps-by-space-grid" className="mt-[18px] grid grid-cols-1 gap-3.5 xl:grid-cols-2">
      {cards.map((card) => (
        <section
          key={card.id}
          data-testid={`space-card-${card.id}`}
          className="rounded-[18px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] px-5 py-[18px]"
        >
          <div className="flex items-center gap-3">
            <span className="grid h-[38px] w-[38px] shrink-0 place-items-center rounded-[11px] bg-[var(--eh-selected-bg)] text-list font-semibold text-[var(--eh-text-muted)]">
              {card.name.trim().charAt(0).toUpperCase() || "S"}
            </span>
            <div className="min-w-0 flex-1">
              <h2 className="truncate text-section-title leading-[1.35] font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
                {card.name}
              </h2>
              <p className="truncate text-list leading-[1.4] text-[var(--eh-text-faint)]">{card.subtitle}</p>
            </div>
            <Button variant="ghost" size="sm" data-testid={`space-card-edit-${card.id}`} onClick={card.onEdit}>
              Edit
            </Button>
          </div>

          <div className="mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Accounts</div>
          {card.accounts.length === 0 ? (
            <p className="py-2 text-caption text-[var(--eh-text-faint)]">No accounts assigned to this space yet.</p>
          ) : (
            <div>
              {card.accounts.map((acc) => {
                const mark = markForConnector(acc.connector);
                const content = (
                  <>
                    <LogoTile
                      src={mark.logo}
                      mono={mark.mono}
                      size="md"
                      className="rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
                    >
                      <Icon name={mark.icon ?? "plug"} className="h-4 w-4" />
                    </LogoTile>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-body leading-[1.35] font-medium text-[var(--eh-text)]">{acc.title}</span>
                      <span className="block truncate text-caption leading-[1.35] text-[var(--eh-text-faint)]">{acc.detail}</span>
                    </span>
                    {privacy.isLocalOnly(connectionSourceKeys(acc.connector, acc.account)) ? (
                      <LocalOnlyBadge className="shrink-0" />
                    ) : (
                      <small className="shrink-0 text-caption tabular-nums text-[var(--eh-text-faint)]">{acc.statusLabel}</small>
                    )}
                  </>
                );
                return acc.onClick ? (
                  <button
                    key={acc.key}
                    type="button"
                    data-testid={`space-account-${card.id}-${acc.key}`}
                    onClick={acc.onClick}
                    className="flex h-[50px] w-full items-center gap-3 rounded-[12px] text-left transition-colors hover:bg-[var(--eh-nav-hover)]"
                  >
                    {content}
                  </button>
                ) : (
                  <div key={acc.key} data-testid={`space-account-${card.id}-${acc.key}`} className="flex h-[50px] items-center gap-3">
                    {content}
                  </div>
                );
              })}
            </div>
          )}

          <div className="mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Projects</div>
          {card.projects.length === 0 ? (
            <p className="text-caption text-[var(--eh-text-faint)]">No projects assigned yet.</p>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {card.projects.map((project) => (
                <span
                  key={project}
                  className="inline-flex h-[26px] items-center rounded-full bg-[var(--eh-surface-raised)] px-2.5 text-caption text-[var(--eh-text-muted)]"
                >
                  {project}
                </span>
              ))}
            </div>
          )}
        </section>
      ))}
    </div>
  );
}
