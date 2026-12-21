import { resolveBotRole, type TeammateRole } from "@/design-system/index.ts";

/**
 * Which character of the cast draws a teammate. The main assistant is always the Lead; a teammate matching a cast
 * role, design role, or preset uses that character; anyone else keeps the same character for the same id.
 */
export function castRoleFor(
  agent: { id: string; name?: string | null; principal?: string | null; preset?: string | null } | null | undefined,
): TeammateRole {
  return resolveBotRole(agent);
}
