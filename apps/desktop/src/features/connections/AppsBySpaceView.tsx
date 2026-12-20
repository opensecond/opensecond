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
 * Approved F1 view: 3-column grid grouping connected accounts and projects under each Space card.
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
    <div data-testid="apps-by-space-grid" className="mt-[18px] grid grid-cols-1 gap-3.5 md:grid-cols-2 xl:grid-cols-3">
      {cards.map((card) => (
        <section
          key={card.id}
          data-testid={`space-card-${card.id}`}
          className="rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-[18px]"
        >
          <div className="flex items-center gap-3">
            <span className="grid h-[38px] w-[38px] shrink-0 place-items-center rounded-[10px] bg-[var(--eh-surface-raised)] text-lead font-bold text-[var(--eh-text)]">
              {card.name.trim().charAt(0).toUpperCase() || "S"}
            </span>
            <div className="min-w-0 flex-1">
              <h2 className="truncate text-card-title font-semibold text-[var(--eh-text)]">{card.name}</h2>
              <p className="truncate text-caption text-[var(--eh-text-faint)]">{card.subtitle}</p>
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
                    <LogoTile src={mark.logo} mono={mark.mono} size="xs" className="h-7 w-7 rounded-[8px]">
                      <Icon name={mark.icon ?? "plug"} className="h-4 w-4" />
                    </LogoTile>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-list text-[var(--eh-text)]">{acc.title}</span>
                      <span className="block truncate text-caption text-[var(--eh-text-faint)]">{acc.detail}</span>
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
                    className="flex w-full items-center gap-2.5 rounded-[var(--eh-radius-sm)] py-[7px] text-left transition-colors hover:bg-[var(--eh-surface-raised)]"
                  >
                    {content}
                  </button>
                ) : (
                  <div key={acc.key} data-testid={`space-account-${card.id}-${acc.key}`} className="flex items-center gap-2.5 py-[7px]">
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
