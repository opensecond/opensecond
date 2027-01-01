import type { TeammateRole } from "@/design-system/index.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";

/**
 * Search & Recall as the approved frame draws it (W4.4, `?demo=1` only): Alex asks "what did Maya say about the roadmap
 * review" and Recall answers from three places, then lists the person, the messages and the notes and tasks it found.
 * Loaded on demand so none of it rides in the first paint.
 */

export type RecallKind = "people" | "chats" | "notes" | "tasks" | "files";

export interface RecallDemoRow {
  id: string;
  kind: RecallKind;
  title: string;
  /** The line under it; `hl` is the phrase shown marked. */
  detail: string;
  hl?: string;
  meta: string;
  face: { role: TeammateRole } | { initials: string } | { icon: "file-text" | "check" };
  /** Where it opens. */
  open: { kind: "person"; personId: string } | { kind: "room"; roomId: number } | { kind: "extension"; routeId: string };
}

export interface RecallDemo {
  /** Words that bring the demo answer up. */
  triggers: readonly string[];
  scope: string;
  answer: { parts: readonly { text: string; bold?: boolean }[]; from: string };
  sources: readonly { icon: "mail" | "message" | "file-text"; label: string }[];
  groups: readonly { label: string; rows: readonly RecallDemoRow[] }[];
}

export const RECALL_DEMO: RecallDemo = {
  triggers: ["maya", "roadmap", "review", "deck"],
  scope: "Personal + Northstar",
  answer: {
    from: "from 3 places",
    parts: [
      { text: "Maya moved the roadmap review to " },
      { text: "Thursday at 10 AM", bold: true },
      { text: " and asked you to keep the deck " },
      { text: "under 10 slides", bold: true },
      { text: ". You said yes by email on Dec 17." },
    ],
  },
  sources: [
    { icon: "mail", label: "Email · Maya Patel · Dec 17" },
    { icon: "message", label: "#launch · Dec 18" },
    { icon: "file-text", label: "Your note · 11:30 AM" },
  ],
  groups: [
    {
      label: "People",
      rows: [
        {
          id: "person-maya",
          kind: "people",
          title: "Maya Patel",
          detail: "Manager at Northstar · next 1:1 Tue Dec 22, 10:00 AM",
          meta: "",
          face: { initials: "MP" },
          open: { kind: "person", personId: "maya-patel" },
        },
      ],
    },
    {
      label: "Messages",
      rows: [
        {
          id: "msg-everyday",
          kind: "chats",
          title: "Everyday in OpenSecond",
          detail: "Maya asked to move the roadmap review to Thursday at 10 AM",
          hl: "roadmap review",
          meta: "Dec 17",
          face: { role: "everyday" },
          open: { kind: "room", roomId: 1 },
        },
        {
          id: "msg-email",
          kind: "chats",
          title: "Email from Maya Patel",
          detail: "“Keep the deck under 10 slides for the roadmap review”",
          hl: "roadmap review",
          meta: "Dec 17",
          face: { initials: "MP" },
          open: { kind: "room", roomId: 1 },
        },
      ],
    },
    {
      label: "Notes & tasks",
      rows: [
        {
          id: "note-mondays",
          kind: "notes",
          title: "Maya prefers updates on Mondays, async.",
          detail: "Your note · Review · Today",
          meta: "11:30 AM",
          face: { icon: "file-text" },
          open: { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly },
        },
        {
          id: "task-deck",
          kind: "tasks",
          title: "Roadmap deck for Thursday",
          detail: "Task · Northstar · due Thu",
          meta: "Open",
          face: { icon: "check" },
          open: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
        },
      ],
    },
  ],
};
