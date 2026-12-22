import type { TaskProposal } from "@/api";

/** What a proposal's card says under its title: the scope, else the summary. */
export function proposalLine(proposal: TaskProposal): string {
  return proposal.scope?.trim() || proposal.summary;
}

/** The card's label: what starting it would make. */
export function proposalLabel(proposal: TaskProposal): string {
  return proposal.kind === "routine" ? "PROPOSED ROUTINE" : "PROPOSED THREAD";
}

/** The card's small line under its title, in sentence case: what starting it would make, and when it would be done. */
export function proposalSubtitle(proposal: TaskProposal): string {
  const kind = proposal.kind === "routine" ? "Proposed routine" : "Proposed thread";
  const eta = proposal.eta?.trim();
  return eta ? `${kind} · ${eta}` : kind;
}
