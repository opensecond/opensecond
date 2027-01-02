import { useConnectionCallback } from "./useConnectionCallback.ts";
import { useEffect, useState } from "react";
import { CUSTOM_CLIENT_CALLBACK } from "@/api/connectionCallback.ts";
import { Button, Dialog } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const steps = [
  ["Enable the Gmail API", "Gmail API library", "https://console.cloud.google.com/apis/library/gmail.googleapis.com"],
  ["Set up Google consent", "Google Auth Platform", "https://console.cloud.google.com/auth/overview"],
  ["Create a web client", "Google OAuth clients", "https://console.cloud.google.com/auth/clients"],
  ["Enter your credentials", "", ""],
  ["Verify the connection", "", ""],
] as const;

export function isGmailAlert(text: string) {
  return (
    /\bgmail\b/i.test(text) &&
    /sign[ -]?in|reauthoriz|reconnect|oauth|gmail api.{0,100}(disabled|not been used)|redirect_uri_mismatch/i.test(text)
  );
}

export function GmailGuideButton({ label }: { label?: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button variant="secondary" onClick={() => setOpen(true)}>
        Gmail setup guide
      </Button>
      {open && <GmailSetupGuide label={label} onClose={() => setOpen(false)} />}
    </>
  );
}

export function GmailSetupGuide({ label, onClose, onEnter }: { label?: string; onClose: () => void; onEnter?: () => void }) {
  const client = useWorkspace((s) => s.getClient());
  const { uri, confirmed } = useConnectionCallback();
  const [page, setPage] = useState(0);
  const [notice, setNotice] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [status, setStatus] = useState<string[]>([]);
  const [title, link, url] = steps[page]!;

  useEffect(() => {
    if (!client) return;
    let current = true;
    void client
      .listConnections({ kind: "app" })
      .then(({ connections }) => {
        if (!current) return;
        const gmail = connections.filter((c) => c.connector === "gmail");
        setStatus(
          gmail.map((c) => {
            const reason = c.health?.lastError ?? "";
            const state =
              c.state === "paused"
                ? "Paused"
                : c.auth === "needs_setup"
                  ? "Setup unfinished"
                  : c.auth === "expired"
                    ? "Sign in again"
                    : /gmail api.*(?:disabled|not been used)|SERVICE_DISABLED/i.test(reason)
                      ? "Enable Gmail API in Google Cloud"
                      : c.health?.status === "down" || c.state === "needs_you"
                        ? "Check connection"
                        : c.auth === "connected"
                          ? "Signed in"
                          : "Check setup";
            return c.label + " · " + state;
          }),
        );
      })
      .catch(() => {
        if (current) setStatus(["Could not check status. Open Connections to retry."]);
      });
    return () => {
      current = false;
    };
  }, [client, refresh]);

  const move = (index: number) => {
    setPage(index);
    setNotice("");
  };
  const openGoogle = async () => {
    try {
      if ((await getDesktopBridge().shell.openExternal(url)) === false) setNotice(url);
    } catch {
      setNotice(url);
    }
  };
  const copy = async () => {
    if (!uri) return;
    try {
      await navigator.clipboard.writeText(uri);
      setNotice("Redirect URI copied");
    } catch {
      setNotice("Select the address above and copy it manually.");
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      title="Gmail setup guide"
      description={label ? "Direct connection · " + label : "Connect Gmail directly to OpenSecond"}
      data-testid="gmail-setup-guide"
      footer={
        <>
          {page > 0 && (
            <Button variant="ghost" onClick={() => move(page - 1)}>
              Back
            </Button>
          )}
          {page === 3 && onEnter && (
            <Button variant="secondary" onClick={onEnter}>
              Enter credentials
            </Button>
          )}
          <Button variant="primary" onClick={() => (page === steps.length - 1 ? onClose() : move(page + 1))}>
            {page === steps.length - 1 ? "Done" : "Next"}
          </Button>
        </>
      }
    >
      <div className="flex gap-1.5" aria-hidden>
        {steps.map(([name], i) => (
          <span key={name} className="h-1 flex-1 rounded-full" style={{ background: i <= page ? "var(--eh-text)" : "var(--eh-border)" }} />
        ))}
      </div>
      <div aria-live="polite" className="mt-4 grid gap-3 text-list leading-relaxed">
        <div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Step {page + 1} of {steps.length}
          </p>
          <h3 className="text-lead font-semibold">{title}</h3>
        </div>
        {(page === 0 || page === 4) && status.length > 0 && (
          <div className="rounded-lg border border-[var(--eh-border)] p-3 text-caption">
            {status.map((line, i) => (
              <p className="break-words" key={i}>
                {line}
              </p>
            ))}
          </div>
        )}
        {page === 0 && (
          <>
            <p>
              Already signed in? If Google reports a disabled API or error 403, use the project number in the error. Avoid creating another
              connection.
            </p>
            <p>
              Select your OAuth client’s project in Google Cloud, or create one for a new setup. Open Gmail API and choose <b>Enable</b>. If
              you see <b>Manage</b>, it’s already enabled.
            </p>
            <p>For an expired sign-in with an existing client, skip to verification and reconnect the same account.</p>
          </>
        )}
        {page === 1 && (
          <>
            <p>
              In Google Auth Platform, choose <b>Get started</b> if prompted. Enter an app name, support email and contact email.
            </p>
            <p>
              For personal Gmail, choose <b>External</b>. While testing, open <b>Audience → Test users</b>, add the Gmail address you’ll
              connect and save. Internal is for eligible accounts in your organization.
            </p>
          </>
        )}
        {page === 2 && (
          <>
            <p>
              In the same project, open <b>Clients → Create client → Web application</b>, or edit your existing web client. Under{" "}
              <b>Authorized redirect URIs</b>, add this address and save.
            </p>
            <code className="select-all break-all rounded-lg border border-[var(--eh-border)] p-3">{uri ?? CUSTOM_CLIENT_CALLBACK}</code>
            {!confirmed && (
              <p>
                Confirm your Home’s public URL with its administrator before copying. Use that URL followed by {CUSTOM_CLIENT_CALLBACK}.
              </p>
            )}
            {uri && (
              <Button variant="secondary" onClick={copy}>
                Copy redirect URI
              </Button>
            )}
            <p>For redirect_uri_mismatch, match the protocol, host, port and path exactly. Do not add a trailing slash.</p>
          </>
        )}
        {page === 3 && (
          <>
            <p>Copy the web client’s ID and secret from Google when you create it. Keep the secret in a password manager.</p>
            <p>
              In OpenSecond’s Gmail connection form, expand <b>Use your own OAuth client</b>. Paste the ID into <b>Client ID</b> and its
              matching secret into <b>Client secret</b>. Never paste either into chat.
            </p>
            <p>
              Choose the Spaces that need access. Leave sending off unless you need it. Continue and approve only the requested permissions
              you want in Google.
            </p>
          </>
        )}
        {page === 4 && (
          <>
            <p>
              Return to Connections → Gmail. If the sign-in expired, choose <b>Sign in again</b> on that account. If you just enabled the
              API, allow a few minutes for the next sync.
            </p>
            <p>
              Check that the intended account is signed in and its health warning clears. An old chat message may still describe an earlier
              error.
            </p>
            {client && (
              <Button
                variant="secondary"
                onClick={() => {
                  setStatus([]);
                  setRefresh((n) => n + 1);
                }}
              >
                Refresh status
              </Button>
            )}
          </>
        )}
        {url && (
          <Button variant="secondary" onClick={openGoogle}>
            Open {link} ↗
          </Button>
        )}
        {page === 0 && (
          <Button variant="ghost" onClick={() => move(4)}>
            Skip to verification
          </Button>
        )}
        {notice && (
          <p role="status" className="select-text break-all text-caption">
            {notice}
          </p>
        )}
      </div>
    </Dialog>
  );
}
