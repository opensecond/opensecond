// License: PolyForm-Noncommercial-1.0.0

import { useMemo } from "react";
import { MathReceipt, promptOf, type LabDesktopHost, type LabDesktopUiKit } from "@opensecond/ext-lab/desktop";
import "@opensecond/ext-lab/desktop/lab.css";
import { Badge, Icon } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { createDesktopLabApi } from "./labHost.ts";

export { promptOf };

const MATH_RECEIPT_UI_KIT: Pick<LabDesktopUiKit, "Badge" | "Icon"> = {
  Badge,
  Icon,
};

/** Desktop host adapter wiring `@opensecond/ext-lab/desktop` `MathReceipt` onto the active workspace chat and client. */
export function DesktopMathReceipt({ messageId }: { messageId: number }) {
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const chat = useWorkspace((s) => s.state?.chat);

  const api = useMemo(() => createDesktopLabApi(client), [client]);
  const host = useMemo<Pick<LabDesktopHost, "api" | "preview">>(() => ({ api, preview }), [api, preview]);

  return <MathReceipt messageId={messageId} chat={chat} host={host} ui={MATH_RECEIPT_UI_KIT} />;
}

export default DesktopMathReceipt;
