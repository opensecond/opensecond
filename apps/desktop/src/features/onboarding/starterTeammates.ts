import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { TeammateRole } from "@/design-system/index.ts";

export type StarterId = "brief" | "renewals" | "releases" | "scout";

export interface StarterTeammate {
  id: StarterId;
  role: TeammateRole;
  name: string;
  /** Its plain Tuesday job. */
  job: string;
  /** A day in its life, shown on the card. */
  moment: { title: string; when: string };
  /** The ready-made teammate it brings in; the Lead does the daily brief itself, so it has none. */
  preset: string | null;
  /** Picked for you, so one tap carries on. */
  preselected: boolean;
}

/** The four first teammates offered during setup, in the order they show. */
export const STARTER_TEAMMATES: readonly StarterTeammate[] = [
  {
    id: "brief",
    role: "lead",
    name: "Daily Brief & Inbox",
    job: "Spots what needs you each morning and drafts replies.",
    moment: { title: "3 replies drafted", when: "Tuesday, 7:00 AM" },
    preset: null,
    preselected: true,
  },
  {
    id: "renewals",
    role: "everyday",
    name: "Calendar & Renewals",
    job: "Catches expiring IDs, bills, and travel changes ahead of time.",
    moment: { title: "Passport: 7 weeks left", when: "Tuesday, 9:30 AM" },
    preset: "auto-renewal-watcher",
    preselected: true,
  },
  {
    id: "releases",
    role: "coder",
    name: "Coding & Releases",
    job: "Watches PRs, runs checks, and pings you when ready to merge.",
    moment: { title: "Checks passed, ready to merge", when: "Tuesday, 1:45 PM" },
    preset: "stale-pr-ci-unblocker",
    preselected: true,
  },
  {
    id: "scout",
    role: "scout",
    name: "Research & Scout",
    job: "Keeps an eye on competitors and new models; only taps you when it matters.",
    moment: { title: "A rival cut prices by $10", when: "Tuesday, 4:20 PM" },
    preset: "competitor-pricing-radar",
    preselected: false,
  },
];

export const DEFAULT_STARTER_PICKS: readonly StarterId[] = STARTER_TEAMMATES.filter((t) => t.preselected).map((t) => t.id);

export interface StarterImportOutcome {
  /** Teammates that joined (or were already there). */
  added: StarterId[];
  /** Teammates the server couldn't add, with why. */
  failed: { id: StarterId; reason: string }[];
  /** The server is a release behind and has no ready-made teammates yet. */
  unsupported: boolean;
}

/**
 * Brings in the picked teammates. The daily brief needs no import: it turns on the Lead's morning digest and meeting
 * prep. A server without teammates (404/405) is not an error; the person can add them later.
 */
export async function importStarterTeammates(client: OpenSecondApiClient, picks: readonly StarterId[]): Promise<StarterImportOutcome> {
  const chosen = STARTER_TEAMMATES.filter((t) => picks.includes(t.id));
  const outcome: StarterImportOutcome = { added: [], failed: [], unsupported: false };
  await Promise.all(
    chosen.map(async (t) => {
      try {
        if (t.preset) await client.importTeammate(t.preset);
        else await client.updateBriefingsConfig({ reportDigestEnabled: true, meetingPrepEnabled: true });
        outcome.added.push(t.id);
      } catch (err) {
        if (err instanceof ApiError && (err.status === 404 || err.status === 405)) {
          outcome.unsupported = true;
          return;
        }
        outcome.failed.push({ id: t.id, reason: err instanceof Error ? err.message : "Couldn't add it" });
      }
    }),
  );
  const order = (id: StarterId) => STARTER_TEAMMATES.findIndex((t) => t.id === id);
  outcome.added.sort((a, b) => order(a) - order(b));
  return outcome;
}
