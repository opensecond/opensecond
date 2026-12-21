import { lazy, Suspense } from "react";
import { AppConnectFlow } from "./AppConnectFlow.tsx";

const ConnectAiPage = lazy(() => import("./connect/ConnectAiPage.tsx").then((m) => ({ default: m.ConnectAiPage })));
const ConnectGmailChromePage = lazy(() =>
  import("./connect/ConnectGmailChromePage.tsx").then((m) => ({ default: m.ConnectGmailChromePage })),
);
const ConnectWhatsAppPage = lazy(() => import("./connect/ConnectWhatsAppPage.tsx").then((m) => ({ default: m.ConnectWhatsAppPage })));

/** Apps › one app's setup (W7.2); AI, Gmail and Chrome, and WhatsApp have their own flows (W8.1–W8.3). */
export function AppConnectPage({ app }: { app: string }) {
  const key = app.trim().toLowerCase();
  const flow =
    key === "ai" || key === "claude" || key === "chatgpt" || key === "ollama" ? (
      <ConnectAiPage />
    ) : key === "gmail" || key === "chrome" ? (
      <ConnectGmailChromePage />
    ) : key === "whatsapp" ? (
      <ConnectWhatsAppPage />
    ) : (
      <AppConnectFlow app={key} />
    );
  return <Suspense fallback={null}>{flow}</Suspense>;
}
