import { Checkbox } from "@/design-system/index.ts";

export type OutlookAccess = {
  readBody: boolean;
  calendar: "none" | "read" | "write";
  backgroundSync: boolean;
  send: boolean;
};

export const BASIC_OUTLOOK: OutlookAccess = { readBody: false, calendar: "none", backgroundSync: false, send: false };

// Older Homes ignore extra request fields and ask for full mail and calendar writes.
// Check the actual consent request before letting the browser open it.
export function matchesOutlookAccess(authorizeUrl: string, access: OutlookAccess) {
  const expected = new Set(["User.Read", access.readBody ? "Mail.Read" : "Mail.ReadBasic"]);
  if (access.calendar === "read") expected.add("Calendars.Read");
  if (access.calendar === "write") expected.add("Calendars.ReadWrite");
  if (access.send) expected.add("Mail.Send");
  if (access.backgroundSync) expected.add("offline_access");
  const url = new URL(authorizeUrl);
  const scopes = url.searchParams.getAll("scope");
  if (url.origin !== "https://login.microsoftonline.com" || scopes.length !== 1) return false;
  const requested = new Set(scopes[0]!.trim().split(/\s+/));
  return requested.size === expected.size && [...expected].every((scope) => requested.has(scope));
}

export function OutlookPermissions({ value, onChange }: { value: OutlookAccess; onChange: (next: OutlookAccess) => void }) {
  return (
    <fieldset className="mt-4 grid gap-3 rounded-xl border border-[var(--eh-border)] p-4">
      <legend className="px-1 text-list font-semibold">Microsoft permissions</legend>
      <p className="text-caption text-[var(--eh-text-muted)]">
        Basic access includes your profile, senders, subjects and dates. Your Home needs a Microsoft app registration for standard sign-in.
        You only need your own registration if you choose a custom client.
      </p>
      <Checkbox
        checked={value.readBody}
        onCheckedChange={(readBody) => onChange({ ...value, readBody })}
        label="Read message bodies and attachments"
      />
      <Checkbox checked={value.send} onCheckedChange={(send) => onChange({ ...value, send })} label="Allow sending mail" />
      <Checkbox
        checked={value.backgroundSync}
        onCheckedChange={(backgroundSync) => onChange({ ...value, backgroundSync })}
        label="Allow background access"
        description="Let OpenSecond renew access after your sign-in expires."
      />
      <label className="flex flex-wrap items-center justify-between gap-2 text-list font-medium">
        Calendar access
        <select
          aria-label="Calendar access"
          value={value.calendar}
          onChange={(e) => onChange({ ...value, calendar: e.target.value as OutlookAccess["calendar"] })}
          className="rounded-lg border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-2 text-[var(--eh-text)]"
        >
          <option value="none">None</option>
          <option value="read">Read events</option>
          <option value="write">Read, edit and delete events</option>
        </select>
      </label>
      <p className="text-caption text-[var(--eh-text-muted)]">
        Review Microsoft's consent screen. Previously granted access may remain. Your Home can store data, and an AI provider may process
        information used in a task.
      </p>
    </fieldset>
  );
}
