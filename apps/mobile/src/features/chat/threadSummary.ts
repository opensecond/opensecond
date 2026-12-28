import { classifyThreadGroup, formatThreadReplyCount } from "@opensecond/client-sync/threadViewModel";
import type { AnchorThread } from "@/api";

/** Formats an anchored task thread summary (`↳ <Title> · <state> · <done>/<total> · <N replies>`). */
export function formatAnchorSummary(thread: AnchorThread): string {
  const state = thread.live ?? thread.status;
  const parts: string[] = [thread.title, state];
  if (thread.planDone != null && thread.planTotal != null && thread.planTotal > 0) {
    parts.push(`${thread.planDone}/${thread.planTotal}`);
  }
  parts.push(formatThreadReplyCount(thread.replies));
  return `↳ ${parts.join(" · ")}`;
}

/** Proposes a concise default title from a parent message's text. */
export function branchTitleFromText(text: string): string {
  const first =
    text
      .split("\n")
      .map((l) => l.trim())
      .find((l) => l.length > 0) ?? "Follow-up thread";
  const cleaned = first.replace(/^[#*\->\s]+/, "");
  const title = cleaned.length > 0 ? cleaned : first;
  return title.length > 80 ? `${title.slice(0, 80)}…` : title;
}

/**
 * A thread as a quiet whisper line under its message ("Working on · Billing PR (4/5)"): the word for where it stands,
 * then its title with its ticks when it has a plan.
 */
export function anchorWhisper(thread: AnchorThread): { lead: string; title: string } {
  const group = classifyThreadGroup({ status: thread.status, live: thread.live ?? null });
  const lead = group === "working" ? "Working on" : group === "resolved" ? "Finished" : "Thread";
  const ticks =
    thread.planDone != null && thread.planTotal != null && thread.planTotal > 0 ? ` (${thread.planDone}/${thread.planTotal})` : "";
  return { lead, title: `${thread.title}${ticks}` };
}
