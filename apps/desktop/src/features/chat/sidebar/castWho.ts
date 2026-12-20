import type { TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";

/** Which character draws a teammate named in a thread or routine: an Agent id or name ("lead" and "main" are the Lead). */
export function roleForWho(who: string | null | undefined): TeammateRole {
  const key = (who ?? "").trim();
  if (!key || key.toLowerCase() === "lead") return "lead";
  return castRoleFor({ id: key, name: key });
}
