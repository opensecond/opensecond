import { partOfDay } from "@/features/team/model";
import { CAST_ROLES } from "@/theme/warm";

const counted = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven"];

/** The welcome's line under its words, for the hour it is: "Good morning. Five teammates are ready when you are." */
export function welcomeLine(hour: number): string {
  const count = counted[CAST_ROLES.length] ?? String(CAST_ROLES.length);
  return `Good ${partOfDay(hour)}. ${count} teammates are ready when you are.`;
}

/** The name a refusal is told under: the computer this pairing is pinned to, else the server's host, else "Your server". */
export function serverLabel(pinned: string | null | undefined, address: string | null | undefined): string {
  if (pinned) return pinned;
  const text = address?.trim() ?? "";
  if (text === "") return "Your server";
  const host = text.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").split(/[/?#]/)[0] ?? "";
  return host === "" ? "Your server" : host;
}
