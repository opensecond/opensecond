---
description: Tasks are every piece of work, yours and your assistant's. Statuses, decisions, projects, workers, and the step-by-step plans behind a server flag.
---

# Tasks and plans

Every piece of work in OpenSecond is a task, whether it's yours or your assistant's. A task has an
owner, a status, a history, and anything it produced. When it needs you, it says so and waits.
Plans, a task's steps ticked off as the work goes, are newer and off by default.

## A task

- **Owner.** You, or your assistant.
- **Status.** To do, working, waiting on you (shown as **Needs you**), done, or archived.
- **Subtasks.** A task can have subtasks, in a tree. A parent is done when every subtask is.
- **History.** Every change, note and reply, in order. Keys that look like secrets are masked
  before a line is stored.
- **What it produced.** Files, links and drafts, opened from the task's page.
- **Runs.** Every turn of work on it, by your assistant or a worker.

## The Tasks list

The desktop app's Tasks list puts what needs you first, then Today, then the rest, with the
archived tasks folded at the foot.

- **Search** covers every task, by its key or by words in its title.
- **The filter bar** narrows by status, owner, when it has to be decided, and project. The app
  remembers your last pick on that device.
- **New task** is in the list's head.
- **Today** is ranked from the hard deadlines against the work left, until a day's four focus
  hours are full.
- On a trackpad, swipe a row right to mark it done, or left to put it off.

## When a task needs you

A task that waits on you carries one decision: a question with a few plain answers (four at
most), or up to six cards to compare. Answer it on the task's page, or reply there in your own
words. Your answer goes back to whoever was working on it.

Your assistant is reminded of an ask that has waited 12 hours, once per check.

Some steps always wait for your OK, whatever the task: a message sent as you, a post, a final step
in the browser, and steps that reach outside such as a push, a merge or a deploy.
[ADR 0018](adr/0018-workers-ultra-and-guard-rails.md) has the rules.

## Your assistant's tasks

A task your assistant owns, with a brief, gets a **worker**: a Claude Code session of its own on the
server, whose tools reach only that task. A worker writes notes into the task's history, can ask you
one question, and marks the task done. Your answer resumes the same session. You can stop a
worker from the task.

Programs on the server's computer can hand your assistant a job too, with `POST /api/tasks` and the key
in the file `--program-key-file` names. Without that file, no program can make a task.

A program that owns a decision, such as a posting queue, can put its own ask on a task with the
same key: `POST /api/tasks/{id}/ask` puts the card under Needs you exactly as the program wrote it,
and can alert your phone; `GET /api/tasks/{id}/answers` reads your answer back; and
`POST /api/tasks/{id}/ask/withdraw` takes the card down when the program settled it another way.
Your assistant isn't woken to ask it, and your answer carries the task on as any answer does.
[The API](api.md) has the details.

### Asks that settle themselves

An ask often waits on something else: another task, a pull request, a release, a build. The
built-in Beliefs plugin reads what each waiting ask says it waits on, in the ask's own words: a pull
request to merge or review, a release or build to upload or publish, a task it is blocked on or
will follow. Something named only for context (in the task's title, or "together with") doesn't
count. When everything it waits on has moved on, it takes the card down and the task's history
says what settled it, for example `Ask withdrawn: settled elsewhere: PR #42 merged`. What counts:

- A task it names is done or archived.
- A pull request it names is merged or closed, a newer release in the same line is out, or a build
  it names is uploaded, as an event from a program says (`POST /api/events`, with words such as
  `PR #42 merged`, `v1.4.0 released` or `build 120 uploaded`).

Chat never takes a card down on its own, and your assistant's own claims are kept but never believed.
An ask that names more than eight things is left to you. `GET /api/plugins/beliefs/receipts` lists
what came down and why; `POST /api/plugins/beliefs/sweep` with `{"dryRun": true}` shows what would,
and `POST /api/plugins/beliefs/config` with `{"closeStaleAsks": false}` keeps every card up and only
writes the receipts.

## Projects and goals

A task can belong to a project, and to an area of that project. Pausing a project until a day
brings it back by itself on that day. Archiving one puts its open tasks that don't need you on
hold, and bringing it back takes exactly those off hold.

Around the tasks sit your goals, ranked by what matters, and a weekly report. The Projects and
Goals screens are hidden by default.

## Plans

A plan is a task's ordered list of steps, kept by whoever does the work, so you can see where it
is without reading the history. Plans are off by default: start the server with `--task-plans` (or
`OPENSECOND_TASK_PLANS=true`) to turn them on.

- **Steps.** Each has a title and a state: to do, doing, done, blocked or skipped, with an
  optional note (what it came to, or what blocks it) and a link to what it produced. A step can
  have sub-steps, one level deep.
- **At a glance.** A task's row and page show the summary (`4 of 9 done · 1 blocked`), the step
  running now, what blocks it, and the estimate. A long plan folds around the current step.
- **Who writes it.** A worker keeps its own task's plan, and a runner session keeps the plan of
  the task it works for. Every brief asks the agent to keep its plan.
- **History.** Each change is one line in the task's history: `Plan set: 7 steps`,
  `Started: Run the tests`, `Blocked: Sign the build — needs the certificate`.
- **No plan.** A task without one says **No plan yet**. When a turn of work ends and the plan is
  still empty, the history says so once.

With plans on, every runner session works for a task. A session you open from the app gets a task
made for it, titled from your first message; rename it if the guess is off. **Move to task…**
moves a session to the task it really belongs to. Sessions linked to no task are listed apart,
so no work leaves the screen.

## See also

- [Channels](channels.md)
- [Servers and runners](servers.md)
- [Memory](memory.md)
- [ADR 0015: tasks, projects, areas and the plan](adr/0015-tasks-projects-and-plan.md)
- [ADR 0035: task plans](adr/0035-task-plans.md)
- [ADR 0018: workers and guard rails](adr/0018-workers-ultra-and-guard-rails.md)
- [api.md](api.md)
