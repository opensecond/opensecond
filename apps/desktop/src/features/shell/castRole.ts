import { TEAMMATE_CAST, TEAMMATE_ROLES, type TeammateRole } from "@/design-system/index.ts";
import { teammateRoleFor } from "@/features/connections/ImportTeammateDialog.tsx";

/**
 * Which character of the cast draws a teammate. The main assistant is always the Lead; a teammate named or keyed after
 * one of the cast (Coder, Scout, Everyday, Guard) is that one; anyone else keeps the same character for the same id.
 */
export function castRoleFor(agent: { id: string; name?: string | null; principal?: string | null } | null | undefined): TeammateRole {
  if (!agent || agent.id === "main" || agent.principal === "owner") return "lead";
  for (const key of [agent.id, agent.name ?? ""]) {
    const k = key.trim().toLowerCase();
    const named = TEAMMATE_ROLES.find((r) => r === k || TEAMMATE_CAST[r].label.toLowerCase() === k);
    if (named && named !== "lead") return named;
  }
  const role = teammateRoleFor(agent.id);
  // The Lead's look stays the main assistant's, so another teammate never looks like it.
  return role === "lead" ? "scout" : role;
}
