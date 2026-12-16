import { useState } from "react";
import { callFailed, callInput, callStatus, detailText, shortText, toolLine, type CallStatus } from "@opensecond/tool-lines";
import type { ChatFile, TodoItem } from "@/api/types.ts";
import { ActivityGlyph, Chip, Icon, cn } from "@/design-system/index.ts";
import { callsLabel, type ToolCallItem } from "./transcriptItems.ts";

const STATUS_WORDS: Record<CallStatus, string> = { running: "running", failed: "failed", ok: "done", done: "done" };

/** A call's mark: a spinner while it runs, a cross when it failed, a tick when it's done. */
function StatusMark({ status }: { status: CallStatus }) {
  if (status === "running") return <ActivityGlyph size="sm" className="shrink-0" />;
  return (
    <Icon
      name={status === "failed" ? "x-circle" : "check-circle"}
      aria-hidden="true"
      className={cn("h-3.5 w-3.5 shrink-0", status === "failed" ? "text-[var(--eh-danger)]" : "text-[var(--eh-text-faint)]")}
    />
  );
}

/** A tool's input or output in its details: cleaned and masked by the caller, the first lines until "Show all". */
function DetailBlock({ title, text, tone }: { title: string; text: string; tone?: "danger" }) {
  const [all, setAll] = useState(false);
  const short = shortText(text);
  return (
    <div className="flex flex-col gap-1">
      <span className="text-micro font-medium text-[var(--eh-text-faint)]">{title}</span>
      <pre
        className={cn(
          "m-0 max-h-60 overflow-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5 font-mono text-caption leading-relaxed whitespace-pre-wrap select-text",
          tone === "danger" ? "text-[var(--eh-danger)]" : "text-[var(--eh-text)]",
        )}
      >
        {all ? text : short.text}
      </pre>
      {short.more && (
        <button
          type="button"
          onClick={() => setAll((v) => !v)}
          className="self-start text-micro font-medium text-[var(--eh-text)] hover:underline"
        >
          {all ? "Show less" : "Show all"}
        </button>
      )}
    </div>
  );
}

function TodoChecklist({ todos }: { todos: readonly TodoItem[] }) {
  return (
    <div className="flex flex-col gap-1">
      {todos.map((todo, idx) => (
        <div key={todo.id ?? idx} className="flex items-center gap-2 text-caption">
          {todo.status === "in_progress" ? (
            <ActivityGlyph size="sm" className="shrink-0" />
          ) : (
            <Icon
              name={todo.status === "completed" ? "check-circle" : "circle"}
              className={cn(
                "h-3.5 w-3.5 shrink-0",
                todo.status === "completed" ? "text-[var(--eh-success)]" : "text-[var(--eh-text-faint)]",
              )}
            />
          )}
          <span
            data-testid={todo.status === "in_progress" ? "session-tool-todo-loader" : undefined}
            className={todo.status === "completed" ? "text-[var(--eh-text-muted)] line-through" : undefined}
          >
            {todo.status === "in_progress" ? (todo.activeForm ?? todo.content) : todo.content}
          </span>
        </div>
      ))}
    </div>
  );
}

/** What a call's line says: its tool's verb and target, a to-do list's progress, a lost result's place. */
function lineOf({ call }: ToolCallItem): string {
  if (call.todos?.length) {
    const done = call.todos.filter((t) => t.status === "completed").length;
    return `Updated the to-do list · ${done} of ${call.todos.length} done`;
  }
  if (call.kind === "result") return "Tool output";
  return toolLine(call);
}

/** The line's own row: its mark, its words on one line, a chevron. A click shows or hides its details. */
function LineRow({
  status,
  line,
  open,
  onToggle,
  testId,
  count,
}: {
  status: CallStatus;
  line: string;
  open: boolean;
  onToggle: () => void;
  testId: string;
  count?: number;
}) {
  return (
    <button
      type="button"
      data-testid={testId}
      data-status={status}
      aria-expanded={open}
      aria-label={`${line}, ${STATUS_WORDS[status]}. ${open ? "Hide details" : "Show details"}`}
      title={open ? "Hide details" : "Show details"}
      onClick={onToggle}
      className="flex w-full items-center gap-2 rounded-[var(--eh-radius-sm)] px-1.5 py-0.5 text-left text-caption text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
    >
      <StatusMark status={status} />
      <span className="min-w-0 flex-1 truncate">{line}</span>
      {count !== undefined && <span className="shrink-0 font-mono text-micro text-[var(--eh-text-faint)]">{count}</span>}
      <Icon name={open ? "chevron-down" : "chevron-right"} className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" />
    </button>
  );
}

/** One tool call as one plain line with its status; its input and output folded behind "Show details". */
export function ToolCallLine({ item, live, onOpenFile }: { item: ToolCallItem; live: boolean; onOpenFile?: (file: ChatFile) => void }) {
  const { call, result } = item;
  const [open, setOpen] = useState(false);
  const status = call.todos?.length ? "ok" : callStatus(item, live);
  const failed = call.kind === "tool" && callFailed(item);
  const input = call.kind === "tool" ? detailText(callInput(call)) : "";
  const output = result?.text ? detailText(result.text) : "";
  return (
    <div className="flex flex-col gap-1.5">
      <LineRow status={status} line={lineOf(item)} open={open} onToggle={() => setOpen((v) => !v)} testId={`session-tool-${call.seq}`} />
      {open && (
        <div className="flex flex-col gap-2.5 pb-3 pl-6">
          {call.todos && call.todos.length > 0 && <TodoChecklist todos={call.todos} />}
          {call.diff && <DetailBlock title="Changes" text={detailText(call.diff)} />}
          {input && !call.diff && <DetailBlock title="Input" text={input} />}
          {output && <DetailBlock title={failed ? "Error" : "Output"} text={output} tone={failed ? "danger" : undefined} />}
          {!input && !output && !call.diff && !call.todos?.length && (
            <span className="text-caption text-[var(--eh-text-faint)]">{status === "running" ? "Still running." : "Nothing to show."}</span>
          )}
          {call.files && call.files.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {call.files.map((f, idx) => (
                <Chip key={`${f.name}-${idx}`} label={f.name} onClick={f.url && onOpenFile ? () => onOpenFile(f) : undefined} />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** A run of calls between the agent's words: one line in words ("Read 2 files, ran a command") that opens into each call. */
export function ToolCallGroup({
  seq,
  calls,
  live,
  onOpenFile,
}: {
  seq: number;
  calls: ToolCallItem[];
  live: boolean;
  onOpenFile?: (file: ChatFile) => void;
}) {
  const [open, setOpen] = useState(false);
  const statuses = calls.map((c) => callStatus(c, live));
  const status: CallStatus = statuses.includes("running") ? "running" : statuses.includes("failed") ? "failed" : "ok";
  return (
    <div className="flex flex-col gap-1">
      <LineRow
        status={status}
        line={callsLabel(calls)}
        open={open}
        onToggle={() => setOpen((v) => !v)}
        testId={`session-tool-group-${seq}`}
        count={calls.length}
      />
      {open && (
        <div className="flex flex-col gap-1 pl-6">
          {calls.map((c) => (
            <ToolCallLine key={c.call.seq} item={c} live={live} onOpenFile={onOpenFile} />
          ))}
        </div>
      )}
    </div>
  );
}
