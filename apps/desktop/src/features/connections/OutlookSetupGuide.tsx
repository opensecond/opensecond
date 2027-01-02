import { useState } from "react";
import { Button, Dialog } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useConnectionCallback } from "./useConnectionCallback.ts";

const steps = ["Find your application ID", "Register the redirect URI", "Return to OpenSecond"];
const entra = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade";
const loopbackHelp = "https://learn.microsoft.com/en-us/entra/identity-platform/reply-url#localhost-exceptions";

export function OutlookSetupGuide({ onClose }: { onClose: () => void }) {
  const { uri, confirmed } = useConnectionCallback();
  const [page, setPage] = useState(0);
  const [notice, setNotice] = useState("");
  const local = uri && ["localhost", "127.0.0.1", "[::1]"].includes(new URL(uri).hostname);
  const move = (next: number) => {
    setNotice("");
    setPage(next);
  };
  const open = async (url: string) => {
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
      onOpenChange={(value) => {
        if (!value) onClose();
      }}
      title="Outlook setup guide"
      description="Use your own Microsoft OAuth client"
      data-testid="outlook-setup-guide"
      footer={
        <>
          {page > 0 && (
            <Button variant="ghost" onClick={() => move(page - 1)}>
              Back
            </Button>
          )}
          {page === steps.length - 1 ? (
            <Button onClick={onClose}>Return to form</Button>
          ) : (
            <Button onClick={() => move(page + 1)}>Next</Button>
          )}
        </>
      }
    >
      <div className="flex gap-1.5" aria-hidden>
        {steps.map((name, i) => (
          <span key={name} className="h-1 flex-1 rounded-full" style={{ background: i <= page ? "var(--eh-text)" : "var(--eh-border)" }} />
        ))}
      </div>
      <div aria-live="polite" className="mt-4 grid gap-3 text-list leading-relaxed">
        <div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Step {page + 1} of {steps.length}
          </p>
          <h3 className="text-lead font-semibold">{steps[page]}</h3>
        </div>
        {page === 0 && (
          <>
            <p>
              In Microsoft Entra, open <b>App registrations</b>. Select your existing OpenSecond app or choose <b>New registration</b>.
            </p>
            <p>
              For Outlook.com or Hotmail, choose an account type that includes personal Microsoft accounts. Name the app and select{" "}
              <b>Register</b>.
            </p>
            <p>
              Under <b>Overview</b>, copy the <b>Application (client) ID</b>. If you cannot register apps, ask your administrator for an
              approved app ID.
            </p>
            <Button variant="secondary" onClick={() => open(entra)}>
              Open Microsoft Entra ↗
            </Button>
          </>
        )}
        {page === 1 && (
          <>
            {uri && (
              <p>
                Under <b>Authentication</b>, add the exact address below for <b>{local ? "Mobile and desktop applications" : "Web"}</b> and
                save.
              </p>
            )}
            {!confirmed && <p>Confirm your Home’s public callback address with its operator before registering it.</p>}
            {uri && (
              <>
                <code className="select-all break-all rounded-lg border border-[var(--eh-border)] p-3">{uri}</code>
                <Button variant="secondary" onClick={copy}>
                  Copy redirect URI
                </Button>
              </>
            )}
            {uri?.startsWith("http://127.0.0.1:") && (
              <>
                <p>
                  For HTTP on 127.0.0.1, use the app’s <b>Manifest</b> editor. Add the address to <code>publicClient.redirectUris</code> and
                  keep any existing entries.
                </p>
                <Button variant="secondary" onClick={() => open(loopbackHelp)}>
                  Open Microsoft redirect instructions ↗
                </Button>
              </>
            )}
          </>
        )}
        {page === 2 && (
          <>
            <p>
              Paste the Application (client) ID into <b>Client ID</b>. For a public desktop app, leave <b>Client secret</b> blank. For a
              confidential web app, use the matching secret only on a Home you trust.
            </p>
            <p>
              Keep calendar access set to <b>None</b> unless you need it. Select <b>Continue</b> only when ready to review Microsoft’s
              permissions.
            </p>
            <p>Returning to the form does not connect an account.</p>
          </>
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
