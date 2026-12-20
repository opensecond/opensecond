import { Badge, Button, Icon, LogoTile, cn } from "@/design-system/index.ts";
import { markForConnector } from "./connectorMarks.ts";

export interface AppGroupAccountRow {
  id: string;
  label: string;
  detail: string;
  statusLabel: string;
  isDefault?: boolean;
  spaceTags?: string[];
  onOpen: () => void;
}

export interface AppGroupCardModel {
  connector: string;
  title: string;
  subtitle: string;
  kind?: string;
  accounts: AppGroupAccountRow[];
  canAddAccount: boolean;
  onOpenGroup: () => void;
  onAddAccount: () => void;
}

export interface AppsByAppViewProps {
  groups: readonly AppGroupCardModel[];
}

/**
 * `By app` grouping inside Apps: clusters multiple accounts of the same connector under one card.
 */
export function AppsByAppView({ groups }: AppsByAppViewProps) {
  if (groups.length === 0) {
    return (
      <div className="mt-5 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-6 text-list text-[var(--eh-text-muted)]">
        No matching apps found.
      </div>
    );
  }

  return (
    <div data-testid="apps-by-app-grid" className="mt-[18px] grid grid-cols-1 gap-3.5 lg:grid-cols-2">
      {groups.map((group) => {
        const mark = markForConnector(group.connector, group.kind);
        const multi = group.accounts.length > 1;
        return (
          <section
            key={group.connector}
            data-testid={`app-group-${group.connector}`}
            className="flex flex-col rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-[18px]"
          >
            <div className="flex items-center gap-3">
              <LogoTile src={mark.logo} mono={mark.mono} size="sm" className="h-10 w-10 rounded-[10px]">
                <Icon name={mark.icon ?? "plug"} className="h-5 w-5" />
              </LogoTile>
              <button type="button" onClick={group.onOpenGroup} className="min-w-0 flex-1 text-left">
                <div className="flex items-center gap-2">
                  <span className="truncate text-card-title font-semibold text-[var(--eh-text)]">{group.title}</span>
                  {multi && <Badge tone="neutral">{group.accounts.length} accounts</Badge>}
                </div>
                <p className="truncate text-caption text-[var(--eh-text-faint)]">{group.subtitle}</p>
              </button>
              {group.canAddAccount && (
                <Button variant="secondary" size="sm" data-testid={`app-group-add-${group.connector}`} onClick={group.onAddAccount}>
                  + Add account
                </Button>
              )}
            </div>

            <div className="mt-3.5 divide-y divide-[var(--eh-border-subtle)] border-t border-[var(--eh-border-subtle)]">
              {group.accounts.map((acc) => (
                <button
                  key={acc.id}
                  type="button"
                  data-testid={`app-group-account-${acc.id}`}
                  onClick={acc.onOpen}
                  className="flex w-full items-center gap-3 py-2.5 text-left transition-colors hover:bg-[var(--eh-surface-raised)]"
                >
                  <span className="grid h-7 w-7 shrink-0 place-items-center rounded-full bg-[var(--eh-surface-raised)] text-caption font-semibold text-[var(--eh-text)]">
                    {acc.label.trim().charAt(0).toUpperCase() || "A"}
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="flex flex-wrap items-center gap-1.5 text-list font-medium text-[var(--eh-text)]">
                      {acc.label}
                      {acc.isDefault && (
                        <span className="rounded-full bg-[var(--eh-text)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-bg)]">
                          Default
                        </span>
                      )}
                      {acc.spaceTags?.map((tag) => (
                        <span
                          key={tag}
                          className="rounded-full border border-[var(--eh-border)] px-2 py-0.5 text-micro font-normal text-[var(--eh-text-muted)]"
                        >
                          {tag}
                        </span>
                      ))}
                    </span>
                    <span className="block truncate text-caption text-[var(--eh-text-faint)]">{acc.detail}</span>
                  </span>
                  <span className={cn("shrink-0 text-caption text-[var(--eh-text-faint)]")}>{acc.statusLabel}</span>
                </button>
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}
