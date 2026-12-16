import type { Issue, Project } from "@/api/types.ts";
import { DropdownMenu, Icon, IconButton, cn, type DropdownMenuProps } from "@/design-system/index.ts";
import { goalDotVar } from "@/features/phase3Data.ts";
import { type DateChoice, deadlineLabel, deadlineTone, effortOf, taskDay } from "./personalTasks.ts";

type MenuEntry = DropdownMenuProps["items"][number];

export interface PersonalTaskRowProps {
  task: Issue;
  project: Project | null;
  today: string;
  emberName: string;
  /** Hides the project when the list is already grouped by it. */
  hideProject?: boolean;
  onOpen: () => void;
  onToggleDone: () => void;
  onSchedule: (choice: DateChoice) => void;
  onHandoff: () => void;
  onPark: () => void;
  onArchive: () => void;
}

const SCHEDULE_CHOICES: readonly { id: DateChoice; label: string; icon: "sun" | "calendar" | "calendar-clock" | "calendar-off" }[] = [
  { id: "today", label: "Today", icon: "sun" },
  { id: "tomorrow", label: "Tomorrow", icon: "calendar" },
  { id: "next_week", label: "Next week", icon: "calendar-clock" },
  { id: "none", label: "No date", icon: "calendar-off" },
];

/** The round completion box: an empty ring, filled with a check once done. */
function CompletionBox({ done, label, onToggle }: { done: boolean; label: string; onToggle: () => void }) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={done}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation();
        onToggle();
      }}
      className={cn(
        "flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-full border-[1.5px] transition-[background-color,border-color,transform] duration-150 active:scale-90",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        done
          ? "border-[var(--eh-text)] bg-[var(--eh-text)] text-[var(--eh-cta-fg)]"
          : "border-[var(--eh-border-heavy)] text-transparent hover:border-[var(--eh-text)] hover:text-[var(--eh-text)]",
      )}
    >
      <Icon name="check" weight="bold" className="h-2.5 w-2.5" aria-hidden="true" />
    </button>
  );
}

/** A personal task: round box, title, project, a quiet deadline pill (warm only when due today or late) and effort. */
export function PersonalTaskRow({
  task,
  project,
  today,
  emberName,
  hideProject = false,
  onOpen,
  onToggleDone,
  onSchedule,
  onHandoff,
  onPark,
  onArchive,
}: PersonalTaskRowProps) {
  const done = task.status === "done";
  const day = taskDay(task);
  const tone = day ? deadlineTone(day, today) : null;
  const effort = effortOf(task.size);
  const projectName = project?.name ?? task.project ?? null;

  const scheduleItems: MenuEntry[] = SCHEDULE_CHOICES.map((c) => ({
    id: c.id,
    label: c.label,
    icon: <Icon name={c.icon} className="h-3.5 w-3.5" />,
    onSelect: () => onSchedule(c.id),
  }));
  const moreItems: MenuEntry[] = [
    {
      id: "handoff",
      label: `Hand off to ${emberName}…`,
      icon: <Icon name="send" className="h-3.5 w-3.5" />,
      onSelect: onHandoff,
    },
    { kind: "separator", id: "sep" },
    { id: "park", label: "Not now", icon: <Icon name="pause-circle" className="h-3.5 w-3.5" />, onSelect: onPark },
    { id: "archive", label: "Archive", icon: <Icon name="archive" className="h-3.5 w-3.5" />, onSelect: onArchive },
  ];

  return (
    <div
      data-testid={`personal-task-${task.id}`}
      className="group flex min-h-[40px] items-center gap-3 rounded-[var(--eh-radius-md)] px-3 py-1.5 transition-colors hover:bg-[var(--eh-hover)] focus-within:bg-[var(--eh-hover)]"
    >
      <CompletionBox done={done} label={done ? `Reopen ${task.title}` : `Complete ${task.title}`} onToggle={onToggleDone} />

      <button
        type="button"
        onClick={onOpen}
        className={cn(
          "min-w-0 flex-1 truncate text-left text-list transition-colors focus-visible:underline focus-visible:outline-none",
          done ? "text-[var(--eh-text-faint)] line-through decoration-[var(--eh-text-faint)]" : "text-[var(--eh-text)]",
        )}
      >
        {task.title}
      </button>

      <div className="flex shrink-0 items-center gap-2 text-caption">
        {projectName && !hideProject && (
          <span
            data-testid={`personal-task-project-${task.id}`}
            className="inline-flex max-w-[150px] items-center gap-1.5 text-[var(--eh-text-faint)]"
          >
            <span aria-hidden="true" className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: goalDotVar(project?.goal) }} />
            <span className="truncate">{projectName}</span>
          </span>
        )}
        {day && tone && !done && (
          <span
            data-testid={`personal-task-deadline-${task.id}`}
            data-tone={tone}
            className={cn(
              "inline-flex h-[20px] items-center gap-1 rounded-full px-2 font-medium tabular-nums",
              tone === "upcoming"
                ? "bg-[var(--eh-control-fill)] text-[var(--eh-text-muted)]"
                : "bg-[var(--eh-warn-soft)] text-[var(--eh-warn-text)]",
            )}
          >
            <Icon name={tone === "upcoming" ? "calendar" : "clock"} className="h-2.5 w-2.5" aria-hidden="true" />
            {deadlineLabel(day, today)}
          </span>
        )}
        {effort && (
          <span
            data-testid={`personal-task-effort-${task.id}`}
            title={effort === "S" ? "Small" : effort === "M" ? "Medium" : "Large"}
            className="inline-flex h-[20px] min-w-[20px] items-center justify-center rounded-[6px] border border-[var(--eh-border-subtle)] px-1 font-mono text-micro font-semibold text-[var(--eh-text-faint)]"
          >
            {effort}
          </span>
        )}
      </div>

      {!done && (
        <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
          {tone !== "today" && tone !== "overdue" && !task.today && (
            <IconButton
              size="sm"
              variant="ghost"
              aria-label={`Do ${task.title} today`}
              tooltip="Today"
              icon={<Icon name="sun" className="h-3.5 w-3.5" />}
              onClick={() => onSchedule("today")}
            />
          )}
          <DropdownMenu
            align="end"
            aria-label="Schedule"
            items={scheduleItems}
            trigger={({ toggle, ...aria }) => (
              <IconButton
                size="sm"
                variant="ghost"
                aria-label={`Schedule ${task.title}`}
                tooltip="Schedule"
                icon={<Icon name="calendar" className="h-3.5 w-3.5" />}
                onClick={toggle}
                {...aria}
              />
            )}
          />
          <IconButton
            size="sm"
            variant="ghost"
            data-testid={`personal-task-handoff-${task.id}`}
            aria-label={`Hand off ${task.title} to ${emberName}`}
            tooltip={`Hand off to ${emberName}`}
            icon={<Icon name="send" className="h-3.5 w-3.5" />}
            onClick={onHandoff}
          />
          <DropdownMenu
            align="end"
            aria-label="Task actions"
            items={moreItems}
            trigger={({ toggle, ...aria }) => (
              <IconButton
                size="sm"
                variant="ghost"
                aria-label={`More actions for ${task.title}`}
                icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
                onClick={toggle}
                {...aria}
              />
            )}
          />
        </div>
      )}
    </div>
  );
}
