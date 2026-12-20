import { useMemo } from "react";
import { Card, CardBody, Icon, LogoTile } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { PERSONAL_MESSAGE_SOURCES, sourceKey } from "./intakePrivacy.ts";
import { LocalOnlyRow, LocalOnlyStatus } from "./LocalOnly.tsx";
import { useIntakePrivacy } from "./useIntakePrivacy.ts";

const NAMES: Record<string, string> = {
  whatsapp: "WhatsApp",
  imessage: "iMessage",
  gmail: "Gmail",
  "google-calendar": "Google Calendar",
  calendar: "Calendar",
  slack: "Slack",
  github: "GitHub",
  linear: "Linear",
  notion: "Notion",
  outlook: "Outlook",
  imap: "Email",
};

/** What a person calls a source key: `gmail:home` reads as `Gmail · home`. */
export function sourceName(key: string): string {
  const [base = key, rest] = key.split(":", 2);
  const name = NAMES[base] ?? base.charAt(0).toUpperCase() + base.slice(1);
  return rest ? `${name} · ${rest}` : name;
}

function Mark({ connector }: { connector: string }) {
  const mark = markForConnector(connector);
  return (
    <LogoTile src={mark.logo} mono={mark.mono} size="xs" className="h-8 w-8 rounded-[9px]">
      <Icon name={mark.icon ?? "plug"} className="h-4 w-4" />
    </LogoTile>
  );
}

/**
 * Settings: every app that brings things in, each with its Local only switch. Personal messages come first and start
 * on; any other key already on the server's list shows too, so nothing kept local is ever hidden.
 */
export function LocalOnlyCard() {
  const privacy = useIntakePrivacy();
  const connections = useWorkspace((s) => s.connectionsCache);
  const keys = useMemo(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    const add = (raw: string) => {
      const k = sourceKey(raw);
      if (k && !seen.has(k)) {
        seen.add(k);
        out.push(k);
      }
    };
    PERSONAL_MESSAGE_SOURCES.forEach(add);
    for (const c of connections) if (c.kind !== "ai" && c.id !== "hands") add(c.connector);
    privacy.config.localOnlySources.forEach(add);
    return out;
  }, [connections, privacy.config.localOnlySources]);

  return (
    <Card data-testid="settings-local-only-card">
      <CardBody className="flex flex-col gap-1 py-3.5">
        <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
          <Icon name="shield-check" className="h-4 w-4" />
          <span>Kept on this computer</span>
        </div>
        <p className="pb-1 text-caption text-[var(--eh-text-muted)]">
          Apps you mark Local only are read here and never sent to cloud AI or a cloud room, even when a teammate asks.
        </p>
        <div className="divide-y divide-[var(--eh-border-subtle)]">
          {keys.map((k) => (
            <LocalOnlyRow
              key={k}
              sourceKey={k}
              title={sourceName(k)}
              leading={<Mark connector={k.split(":")[0] ?? k} />}
              {...(PERSONAL_MESSAGE_SOURCES.includes(k) ? { onNote: "Private chats never leave your machine or touch cloud AI." } : {})}
            />
          ))}
        </div>
        <LocalOnlyStatus className="pt-1" />
      </CardBody>
    </Card>
  );
}
