import { useState, type KeyboardEvent } from "react";
import type { ConnectorRoutingView, WhenUnsurePolicy } from "@/api/types.ts";
import { Button, Icon, Input, LogoTile, Select, cn } from "@/design-system/index.ts";
import { markForConnector } from "./connectorMarks.ts";
import { GmailGuideButton } from "./GmailSetupGuide.tsx";

export interface MultiAccountCardModel {
  id: string;
  label: string;
  detail: string;
  tag?: string;
  summary: string;
  projectsLine: string;
  actionsThisWeek: number;
  paused?: boolean;
  readOnly?: boolean;
}

export interface ConnectorMultiAccountViewProps {
  connector: string;
  title: string;
  categoryLabel: string;
  accounts: readonly MultiAccountCardModel[];
  routing: ConnectorRoutingView;
  availableProjects: readonly string[];
  saving?: boolean;
  onBack: () => void;
  onOpenAccount: (connectionId: string) => void;
  onAddAccount: () => void;
  onSaveRouting: (next: ConnectorRoutingView) => void;
}

const REPLY_OPTIONS = [
  { value: "same", label: "Same account" },
  { value: "default", label: "Default account" },
] as const;

const UNSURE_OPTIONS = [
  { value: "ask", label: "Ask me" },
  { value: "default", label: "Use default" },
] as const;

function moveItem<T>(items: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= items.length || to >= items.length) return [...items];
  const next = [...items];
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item!);
  return next;
}

function SectionLabel({ label, note }: { label: string; note?: string }) {
  return (
    <div className="mt-7 mb-2 flex items-baseline justify-between text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
      <span>{label}</span>
      {note && <span className="text-caption font-normal tracking-normal normal-case">{note}</span>}
    </div>
  );
}

/**
 * Approved C1 view: unified connector page when 2+ accounts exist (e.g. Gmail Personal + Work),
 * with drag-and-drop & keyboard priority reordering, routing rules, 4-step summary, and privacy note.
 */
export function ConnectorMultiAccountView({
  connector,
  title,
  categoryLabel,
  accounts,
  routing,
  availableProjects,
  saving = false,
  onBack,
  onOpenAccount,
  onAddAccount,
  onSaveRouting,
}: ConnectorMultiAccountViewProps) {
  const [draggedId, setDraggedId] = useState<string | null>(null);
  const [dragOverId, setDragOverId] = useState<string | null>(null);
  const [editingProjects, setEditingProjects] = useState(false);
  const [newProjectName, setNewProjectName] = useState("");
  const [newProjectAccount, setNewProjectAccount] = useState<string>(accounts[0]?.id ?? "");

  const orderedAccounts = (() => {
    const byId = new Map(accounts.map((a) => [a.id, a]));
    const out: MultiAccountCardModel[] = [];
    for (const id of routing.priorityOrder) {
      const hit = byId.get(id);
      if (hit) {
        out.push(hit);
        byId.delete(id);
      }
    }
    for (const remaining of byId.values()) out.push(remaining);
    return out;
  })();

  const mark = markForConnector(connector);
  const isMail = connector === "gmail" || connector === "outlook" || connector === "imap";

  const commitOrder = (nextOrdered: readonly MultiAccountCardModel[]) => {
    onSaveRouting({
      ...routing,
      priorityOrder: nextOrdered.map((a) => a.id),
    });
  };

  const handleDrop = (targetId: string) => {
    if (!draggedId || draggedId === targetId) {
      setDraggedId(null);
      setDragOverId(null);
      return;
    }
    const fromIdx = orderedAccounts.findIndex((a) => a.id === draggedId);
    const toIdx = orderedAccounts.findIndex((a) => a.id === targetId);
    commitOrder(moveItem(orderedAccounts, fromIdx, toIdx));
    setDraggedId(null);
    setDragOverId(null);
  };

  const handleKeyReorder = (e: KeyboardEvent<HTMLElement>, index: number) => {
    if (!e.altKey) return;
    if (e.key === "ArrowUp" && index > 0) {
      e.preventDefault();
      commitOrder(moveItem(orderedAccounts, index, index - 1));
    } else if (e.key === "ArrowDown" && index < orderedAccounts.length - 1) {
      e.preventDefault();
      commitOrder(moveItem(orderedAccounts, index, index + 1));
    }
  };

  const projectEntries = Object.entries(routing.projectDefaults ?? {});
  const projectSummary =
    projectEntries.length > 0
      ? projectEntries
          .slice(0, 3)
          .map(([proj, connId]) => {
            const acc = orderedAccounts.find((a) => a.id === connId);
            return `${proj} uses ${acc?.label ?? connId}`;
          })
          .join(", ")
      : "No project defaults set yet";

  const accountOptions = orderedAccounts.map((a) => ({ value: a.id, label: a.label }));

  const addProjectMapping = () => {
    const key = newProjectName.trim();
    const target = newProjectAccount || orderedAccounts[0]?.id;
    if (!key || !target) return;
    onSaveRouting({
      ...routing,
      projectDefaults: {
        ...routing.projectDefaults,
        [key]: target,
      },
    });
    setNewProjectName("");
  };

  return (
    <div data-testid={`multi-account-view-${connector}`} className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <header className="flex items-center gap-4 border-b border-[var(--eh-border-subtle)] px-8 pt-[22px] pb-5">
        <LogoTile src={mark.logo} mono={mark.mono} size="lg" className="h-[52px] w-[52px]">
          <Icon name={mark.icon ?? "plug"} className="h-[22px] w-[22px]" />
        </LogoTile>
        <div className="min-w-0 flex-1">
          <p className="mb-1.5 text-caption text-[var(--eh-text-faint)]">
            <button type="button" data-testid="multi-account-back" className="hover:text-[var(--eh-text)]" onClick={onBack}>
              Apps
            </button>
            {categoryLabel ? ` · ${categoryLabel}` : ""}
          </p>
          <h1 className="flex flex-wrap items-center gap-3 text-screen-title font-semibold tracking-[-0.02em]">
            {title}
            <span className="inline-flex h-[26px] items-center gap-1.5 rounded-full border border-[var(--eh-border)] px-2.5 text-caption font-medium tracking-normal text-[var(--eh-text)]">
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
              {orderedAccounts.length} {orderedAccounts.length === 1 ? "account" : "accounts"}
            </span>
          </h1>
          <p className="mt-1 text-list text-[var(--eh-text-muted)]">One connection, one set of rules for each account</p>
        </div>
        {connector === "gmail" && <GmailGuideButton />}
        <Button variant="secondary" size="lg" data-testid="multi-account-add-btn" onClick={onAddAccount}>
          Add an account
        </Button>
      </header>

      <div className="flex min-h-0 flex-1">
        <div className="min-h-0 max-w-[820px] flex-1 overflow-y-auto px-10 pb-8">
          <SectionLabel label="Accounts" note="Drag to change the order" />
          <div data-testid="multi-account-list" className="flex flex-col gap-2.5">
            {orderedAccounts.map((acc, index) => {
              const isDefault = index === 0;
              const isDragTarget = dragOverId === acc.id && draggedId !== acc.id;
              return (
                <div
                  key={acc.id}
                  data-testid={`multi-account-card-${acc.id}`}
                  data-default={isDefault ? "true" : "false"}
                  draggable
                  onDragStart={(e) => {
                    setDraggedId(acc.id);
                    e.dataTransfer?.setData("text/plain", acc.id);
                  }}
                  onDragOver={(e) => {
                    e.preventDefault();
                    setDragOverId(acc.id);
                  }}
                  onDragLeave={() => {
                    if (dragOverId === acc.id) setDragOverId(null);
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    handleDrop(acc.id);
                  }}
                  onDragEnd={() => {
                    setDraggedId(null);
                    setDragOverId(null);
                  }}
                  onKeyDown={(e) => handleKeyReorder(e, index)}
                  className={cn(
                    "flex items-center gap-3.5 rounded-[var(--eh-radius-lg)] border bg-[var(--eh-card-bg)] px-4 py-3.5 transition-colors",
                    isDragTarget
                      ? "border-[var(--eh-text)]"
                      : isDefault
                        ? "border-[var(--eh-border-heavy)]"
                        : "border-[var(--eh-border-subtle)]",
                  )}
                >
                  <button
                    type="button"
                    aria-label={`Open ${acc.label} account`}
                    onClick={() => onOpenAccount(acc.id)}
                    className="flex min-w-0 flex-1 items-center gap-3.5 text-left"
                  >
                    <span className="grid h-9 w-9 shrink-0 place-items-center rounded-full bg-[var(--eh-surface-raised)] text-list font-semibold text-[var(--eh-text)]">
                      {acc.label.trim().charAt(0).toUpperCase() || "A"}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="flex flex-wrap items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                        {acc.label}
                        {isDefault && (
                          <span className="rounded-full bg-[var(--eh-text)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-bg)]">
                            Default
                          </span>
                        )}
                        {acc.tag && (
                          <span className="rounded-full border border-[var(--eh-border)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-text-muted)]">
                            {acc.tag}
                          </span>
                        )}
                        {acc.paused && (
                          <span className="rounded-full border border-[var(--eh-border)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-faint)]">
                            Paused
                          </span>
                        )}
                      </span>
                      <span className="mt-0.5 block truncate text-caption text-[var(--eh-text-faint)]">
                        {acc.detail} · {acc.summary}
                      </span>
                    </span>
                    <span className="shrink-0 text-right text-caption text-[var(--eh-text-muted)]">
                      {acc.projectsLine && <span className="block">{acc.projectsLine}</span>}
                      <span className="block tabular-nums">
                        {acc.actionsThisWeek} {acc.actionsThisWeek === 1 ? "action" : "actions"} this week
                      </span>
                    </span>
                  </button>

                  <div className="flex shrink-0 flex-col gap-0.5">
                    <button
                      type="button"
                      data-testid={`move-up-${acc.id}`}
                      aria-label={`Move ${acc.label} up`}
                      disabled={index === 0 || saving}
                      onClick={() => commitOrder(moveItem(orderedAccounts, index, index - 1))}
                      className="grid h-6 w-6 place-items-center rounded-[6px] text-[var(--eh-text-muted)] hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)] disabled:opacity-30"
                    >
                      <Icon name="chevron-up" className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      data-testid={`move-down-${acc.id}`}
                      aria-label={`Move ${acc.label} down`}
                      disabled={index === orderedAccounts.length - 1 || saving}
                      onClick={() => commitOrder(moveItem(orderedAccounts, index, index + 1))}
                      className="grid h-6 w-6 place-items-center rounded-[6px] text-[var(--eh-text-muted)] hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)] disabled:opacity-30"
                    >
                      <Icon name="chevron-down" className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              );
            })}

            <button
              type="button"
              data-testid="multi-account-add-row"
              onClick={onAddAccount}
              className="flex items-center gap-2.5 rounded-[var(--eh-radius-lg)] border border-dashed border-[var(--eh-border)] px-4 py-3.5 text-left text-list text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)]"
            >
              <span className="grid h-6 w-6 shrink-0 place-items-center rounded-full bg-[var(--eh-surface-raised)] font-medium text-[var(--eh-text)]">
                +
              </span>
              {connector === "gmail" ? "Add another Gmail account, like a shared family inbox" : `Add another ${title} account`}
            </button>
          </div>

          <SectionLabel label="Which account it uses" note="Applies to every task" />

          <div className="divide-y divide-[var(--eh-border-subtle)] border-b border-[var(--eh-border-subtle)]">
            <div className="flex items-center gap-6 py-3.5">
              <div className="min-w-0 flex-1">
                <div className="text-list font-medium text-[var(--eh-text)]">
                  {isMail ? "Replying to an email" : "Replying in a thread"}
                </div>
                <div className="mt-0.5 text-caption text-[var(--eh-text-faint)]">
                  {isMail ? "Always replies from the account the email came to" : "Replies using the account the thread started on"}
                </div>
              </div>
              <div className="w-[152px] shrink-0" data-testid="routing-reply-select">
                <Select
                  options={REPLY_OPTIONS}
                  value={routing.replyUsesOriginal ? "same" : "default"}
                  disabled={saving}
                  onChange={(val) =>
                    onSaveRouting({
                      ...routing,
                      replyUsesOriginal: val === "same",
                    })
                  }
                />
              </div>
            </div>

            <div className="py-3.5">
              <div className="flex items-center gap-6">
                <div className="min-w-0 flex-1">
                  <div className="text-list font-medium text-[var(--eh-text)]">Something new in a project</div>
                  <div className="mt-0.5 text-caption text-[var(--eh-text-faint)]">{projectSummary}</div>
                </div>
                <button
                  type="button"
                  data-testid="routing-project-defaults-toggle"
                  onClick={() => setEditingProjects((v) => !v)}
                  className="inline-flex h-8 shrink-0 items-center gap-2 rounded-full border border-[var(--eh-border)] px-3.5 text-list text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)]"
                >
                  Project&apos;s account
                  <Icon name={editingProjects ? "chevron-up" : "chevron-down"} className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" />
                </button>
              </div>

              {editingProjects && (
                <div
                  data-testid="routing-project-editor"
                  className="mt-3 space-y-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3"
                >
                  {projectEntries.map(([proj, connId]) => (
                    <div key={proj} className="flex items-center gap-2">
                      <span className="min-w-0 flex-1 truncate text-list text-[var(--eh-text)]">{proj}</span>
                      <div className="w-[140px]">
                        <Select
                          options={accountOptions}
                          value={connId}
                          disabled={saving}
                          onChange={(nextId) =>
                            onSaveRouting({
                              ...routing,
                              projectDefaults: {
                                ...routing.projectDefaults,
                                [proj]: nextId,
                              },
                            })
                          }
                        />
                      </div>
                      <Button
                        variant="ghost"
                        size="sm"
                        aria-label={`Remove ${proj} mapping`}
                        onClick={() => {
                          const nextDefaults = { ...routing.projectDefaults };
                          delete nextDefaults[proj];
                          onSaveRouting({ ...routing, projectDefaults: nextDefaults });
                        }}
                      >
                        Remove
                      </Button>
                    </div>
                  ))}

                  <div className="flex flex-wrap items-center gap-2 pt-2">
                    <div className="min-w-[160px] flex-1">
                      <Input
                        aria-label="Project name"
                        placeholder={availableProjects[0] ?? "Project name"}
                        value={newProjectName}
                        onChange={(e) => setNewProjectName(e.target.value)}
                      />
                    </div>
                    <div className="w-[140px]">
                      <Select
                        options={accountOptions}
                        value={newProjectAccount || orderedAccounts[0]?.id || ""}
                        onChange={setNewProjectAccount}
                      />
                    </div>
                    <Button variant="secondary" size="sm" disabled={!newProjectName.trim() || saving} onClick={addProjectMapping}>
                      Add
                    </Button>
                  </div>
                </div>
              )}
            </div>

            <div className="flex items-center gap-6 py-3.5">
              <div className="min-w-0 flex-1">
                <div className="text-list font-medium text-[var(--eh-text)]">When it is not sure</div>
                <div className="mt-0.5 text-caption text-[var(--eh-text-faint)]">
                  Reading falls back to the default. Sending always asks.
                </div>
              </div>
              <div className="w-[140px] shrink-0" data-testid="routing-unsure-select">
                <Select
                  options={UNSURE_OPTIONS}
                  value={routing.whenUnsure ?? "ask"}
                  disabled={saving}
                  onChange={(val: WhenUnsurePolicy) =>
                    onSaveRouting({
                      ...routing,
                      whenUnsure: val,
                    })
                  }
                />
              </div>
            </div>
          </div>
        </div>

        <aside className="hidden w-[380px] shrink-0 overflow-y-auto border-l border-[var(--eh-border-subtle)] p-6 lg:block">
          <div className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
            How it picks, in order
          </div>
          {[
            { n: 1, lead: "You named one.", body: '"Send it from work" always wins.' },
            { n: 2, lead: "It is a reply.", body: isMail ? "Same account the email came to." : "Same account the thread started on." },
            { n: 3, lead: "The task has a project.", body: "The account linked to that project." },
            {
              n: 4,
              lead: "Nothing fits.",
              body: "Reads search all accounts. Anything sent asks you, once, and remembers.",
            },
          ].map((step) => (
            <div key={step.n} className="flex gap-3 border-b border-[var(--eh-border-subtle)] py-2.5">
              <span className="grid h-5 w-5 shrink-0 place-items-center rounded-full border border-[var(--eh-border)] text-micro font-semibold text-[var(--eh-text)]">
                {step.n}
              </span>
              <div className="text-caption leading-[1.6] text-[var(--eh-text-muted)]">
                <b className="font-semibold text-[var(--eh-text)]">{step.lead}</b> {step.body}
              </div>
            </div>
          ))}

          <div className="mt-[26px] mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Search</div>
          <p className="text-caption leading-[1.6] text-[var(--eh-text-muted)]">
            {isMail
              ? '"Find the Air Canada booking" looks in every account and says where it found it.'
              : `Searches look across every ${title} account and say where each result came from.`}
          </p>

          <div className="mt-[26px] mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Kept apart</div>
          <p className="text-caption leading-[1.6] text-[var(--eh-text-muted)]">
            Each account has its own sign-in and its own rules. Work email is never used to draft a personal reply.
          </p>
        </aside>
      </div>
    </div>
  );
}
