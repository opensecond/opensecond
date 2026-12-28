import { OpsReportReceiptPill as ExtOpsReportReceiptPill } from "@opensecond/ext-ops/mobile";
import type { OpsReportReceiptBlock } from "@/api";
import { useOpsMobileUiKit } from "@/plugins/mobileHostUiKit";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { toOpsOutboxEntry } from "./opsBlocks";

export interface OpsReportReceiptPillProps {
  receipt?: OpsReportReceiptBlock | null;
  localEntry?: LocalOpsReportEntry | null;
  serverUnreachable?: boolean;
  align?: "left" | "right";
  onPress?: (roomId: number, messageId: number) => void;
  onOpenReview?: () => void;
  onRetryLocal?: () => void;
}

/** Quiet receipt pill beneath a reported message rendered by `@opensecond/ext-ops/mobile`. */
export function OpsReportReceiptPill(props: OpsReportReceiptPillProps) {
  const ui = useOpsMobileUiKit();
  const { localEntry, ...rest } = props;
  return <ExtOpsReportReceiptPill {...rest} localEntry={toOpsOutboxEntry(localEntry)} ui={ui} />;
}
