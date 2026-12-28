import {
  OPS_REPORT_DIGEST_VERSION,
  OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestAuthorKindFromSource,
  trimOpsWhitespace,
} from "@opensecond/connect/ops-digest";
import type { OpsDigestBridge } from "@opensecond/ext-ops/model";
import { ReportToOpsSheet as ExtReportToOpsSheet } from "@opensecond/ext-ops/mobile";
import { useMemo } from "react";
import type { ChatMsg } from "@/api";
import { createMobileHostUi } from "@/plugins/hostUi";
import { useOpsMobileUiKit } from "@/plugins/mobileHostUiKit";
import { api, syncEngine } from "@/services";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { toOpsOutboxEntry } from "./opsBlocks";
import { collectMobileOpsTelemetry } from "./opsTelemetry";

export interface ReportToOpsSheetProps {
  message: ChatMsg | null;
  roomId: number;
  roomName?: string;
  spaceName?: string;
  localEntry?: LocalOpsReportEntry | null;
  previousReportId?: number | null;
  noInternet: boolean;
  serverUnreachable: boolean;
  onFallback: boolean;
  onClose: () => void;
  onJumpToRoomMessage: (roomId: number, messageId: number) => void;
  onAlreadyReported?: (targetRoomId: number, reportMessageId: number) => void;
}

const OPS_DIGEST_BRIDGE: OpsDigestBridge = {
  digestVersion: OPS_REPORT_DIGEST_VERSION,
  noteMaxChars: OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  trimOpsWhitespace,
  opsDigestAuthorKindFromSource,
  computeOpsReportDigest,
  computeOpsExcerptDigest,
};

/** Thin mobile adapter delegating confirmation sheet UX to `@opensecond/ext-ops/mobile`. */
export function ReportToOpsSheet(props: ReportToOpsSheetProps) {
  const ui = useOpsMobileUiKit();
  const hostUi = useMemo(() => createMobileHostUi(), []);
  const { localEntry, ...rest } = props;
  return (
    <ExtReportToOpsSheet
      {...rest}
      localEntry={toOpsOutboxEntry(localEntry)}
      ui={ui}
      hostUi={hostUi}
      digest={OPS_DIGEST_BRIDGE}
      collectTelemetry={collectMobileOpsTelemetry}
      previewReport={(messageId) => api.ops.preview(messageId)}
      createReport={(request) => api.ops.createReport(request)}
      onHoldOpsReport={(clientId, held) => syncEngine?.holdOpsReport?.(clientId, held)}
      onEnqueueOpsReport={(payload) => syncEngine?.enqueueOpsReport?.(payload)}
      onUpdateAndResendOpsReport={(clientId, payload) => syncEngine?.updateAndResendOpsReport?.(clientId, payload)}
      onDiscardOpsReport={(clientId) => syncEngine?.discardOpsReport?.(clientId)}
      onRecordOpsReportSent={(roomId, messageId, response) => syncEngine?.recordOpsReportSent?.(roomId, messageId, response)}
    />
  );
}
