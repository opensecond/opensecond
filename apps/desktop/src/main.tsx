// Before anything else: settings saved before the rename read under their new keys (legacyStorageStartup.ts).
import "./state/legacyStorageStartup.ts";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./design-system/theme/inter.css";
import "./design-system/theme/serif.css";
import "./design-system/theme/tokens.css";
import { App } from "./app/App.tsx";

const rootElement = document.getElementById("root");
if (!rootElement) {
  throw new Error("Missing #root mount container");
}

createRoot(rootElement).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
