import { useState, type Ref } from "react";
import type { Project, RoomRow } from "@/api/types.ts";
import { DropdownMenu, Icon, cn, type DropdownMenuProps } from "@/design-system/index.ts";
import { fireAndForget, goalDotVar } from "@/features/phase3Data.ts";
import { EFFORTS, type DateChoice, type Effort } from "./personalTasks.ts";

export interface QuickAddDraft {
  title: string;
  projectId: number | null;
  channelId?: number | null;
  date: DateChoice;
  effort: Effort | null;
}

export interface QuickAddBarProps {
  projects: readonly Project[];
  channels?: readonly RoomRow[];
  defaultChannelId?: number | null;
  /** The day new tasks start on (Today on the Today tab). */
  defaultDate: DateChoice;
  onAdd: (draft: QuickAddDraft) => Promise<boolean>;
  inputRef?: Ref<HTMLInputElement>;
}

const DATE_LABELS: Record<DateChoice, string> = {
  today: "Today",
  tomorrow: "Tomorrow",
  next_week: "Next week",
  none: "No date",
};

const PILL =
  "inline-flex h-[26px] shrink-0 items-center gap-1.5 rounded-full px-2.5 text-caption transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]";

/** One line to capture a personal task: Enter adds it at once; project, day and effort sit inline beside it. */
export function QuickAddBar({ projects, channels = [], defaultChannelId = null, defaultDate, onAdd, inputRef }: QuickAddBarProps) {
  const [title, setTitle] = useState("");
  const [projectId, setProjectId] = useState<number | null>(null);
  const [channelId, setChannelId] = useState<number | null>(defaultChannelId);
  const [date, setDate] = useState<DateChoice | null>(null);
  const [effort, setEffort] = useState<Effort | null>(null);
  const [adding, setAdding] = useState(false);

  const effectiveDate = date ?? defaultDate;
  const project = projectId != null ? (projects.find((p) => p.id === projectId) ?? null) : null;
  const activeChannelId = channelId ?? defaultChannelId;
  const channel = activeChannelId != null ? (channels.find((c) => c.id === activeChannelId) ?? null) : null;

  const submit = async () => {
    const clean = title.trim();
    if (!clean || adding) return;
    setAdding(true);
    try {
      const ok = await onAdd({ title: clean, projectId, channelId: activeChannelId, date: effectiveDate, effort });
      if (ok) {
        setTitle("");
        setDate(null);
        setEffort(null);
      }
    } finally {
      setAdding(false);
    }
  };

  const projectItems: DropdownMenuProps["items"] = [
    { id: "none", label: "No project", onSelect: () => setProjectId(null) },
    ...projects.map((p) => ({
      id: `p-${p.id}`,
      label: p.name,
      icon: <span aria-hidden="true" className="h-2 w-2 rounded-full" style={{ backgroundColor: goalDotVar(p.goal) }} />,
      onSelect: () => setProjectId(p.id),
    })),
  ];
  const channelItems: DropdownMenuProps["items"] = [
    { id: "ch-none", label: "No channel", onSelect: () => setChannelId(null) },
    ...channels.map((c) => ({
      id: `ch-${c.id}`,
      label: c.name,
      icon: <Icon name={c.visibility === "public" ? "hash" : "lock"} className="h-3 w-3" aria-hidden="true" />,
      onSelect: () => setChannelId(c.id),
    })),
  ];
  const dateItems: DropdownMenuProps["items"] = (Object.keys(DATE_LABELS) as DateChoice[]).map((choice) => ({
    id: choice,
    label: DATE_LABELS[choice],
    onSelect: () => setDate(choice),
  }));

  return (
    <div
      data-testid="quick-add"
      className="flex items-center gap-2 rounded-[var(--eh-radius-field)] border border-[var(--eh-border)] bg-[var(--eh-input-bg)] py-1.5 pr-1.5 pl-3 eh-recessed transition-colors focus-within:border-[var(--eh-text)]"
    >
      <Icon name="plus" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
      <input
        ref={inputRef}
        aria-label="Add a personal task"
        placeholder="Add a personal task..."
        value={title}
        disabled={adding}
        onChange={(e) => setTitle(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            fireAndForget(submit());
          } else if (e.key === "Escape") {
            setTitle("");
          }
        }}
        className="h-[30px] min-w-0 flex-1 bg-transparent text-list text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
      />

      {channels.length > 0 && (
        <DropdownMenu
          align="end"
          aria-label="Channel"
          items={channelItems}
          trigger={({ toggle, ...aria }) => (
            <button
              type="button"
              data-testid="quick-add-channel"
              onClick={toggle}
              className={cn(PILL, "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]")}
              {...aria}
            >
              <Icon name={channel?.visibility === "public" ? "hash" : "lock"} className="h-3 w-3" aria-hidden="true" />
              <span className="max-w-[110px] truncate">{channel?.name ?? "Channel"}</span>
            </button>
          )}
        />
      )}

      <DropdownMenu
        align="end"
        aria-label="Project"
        items={projectItems}
        trigger={({ toggle, ...aria }) => (
          <button
            type="button"
            data-testid="quick-add-project"
            onClick={toggle}
            className={cn(PILL, "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]")}
            {...aria}
          >
            {project ? (
              <span aria-hidden="true" className="h-2 w-2 rounded-full" style={{ backgroundColor: goalDotVar(project.goal) }} />
            ) : (
              <Icon name="folder" className="h-3 w-3" aria-hidden="true" />
            )}
            <span className="max-w-[120px] truncate">{project?.name ?? "Project"}</span>
          </button>
        )}
      />

      <DropdownMenu
        align="end"
        aria-label="Day"
        items={dateItems}
        trigger={({ toggle, ...aria }) => (
          <button
            type="button"
            data-testid="quick-add-date"
            onClick={toggle}
            className={cn(
              PILL,
              effectiveDate === "none"
                ? "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
                : "bg-[var(--eh-control-fill)] font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-control-fill-hover)]",
            )}
            {...aria}
          >
            <Icon name={effectiveDate === "today" ? "sun" : "calendar"} className="h-3 w-3" aria-hidden="true" />
            <span>{effectiveDate === "none" ? "Date" : DATE_LABELS[effectiveDate]}</span>
          </button>
        )}
      />

      <div role="group" aria-label="Effort" className="flex shrink-0 items-center gap-0.5 rounded-full bg-[var(--eh-control-fill)] p-0.5">
        {EFFORTS.map((e) => (
          <button
            key={e}
            type="button"
            aria-pressed={effort === e}
            aria-label={`Effort ${e === "S" ? "small" : e === "M" ? "medium" : "large"}`}
            onClick={() => setEffort((cur) => (cur === e ? null : e))}
            className={cn(
              "h-[22px] w-[24px] rounded-full font-mono text-micro font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
              effort === e
                ? "bg-[var(--eh-surface-raised)] text-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]"
                : "text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]",
            )}
          >
            {e}
          </button>
        ))}
      </div>
    </div>
  );
}
