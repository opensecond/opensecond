export {
  createOutboxProcessor,
  generateClientId,
  type CreateNoteMutationPayload,
  type DecideApprovalMutationPayload,
  type DiarySaveMutationPayload,
  type DurableMutationEntry,
  type LocalOpsReportEntry,
  type OpsReportOutboxPayload,
  type OpsReviewReason,
  type OutboxExecutionResult,
  type OutboxKind,
  type OutboxProcessor,
  type OutboxProcessorOptions,
  type PatchRoomOutboxPayload,
  type PinMessageMutationPayload,
  type SeenOutboxPayload,
  type SendMessageOutboxPayload,
} from "@opensecond/client-sync/outbox";

/** Extension-owned outbox mutation kind for offline task creation. */
export const CREATE_TASK_OUTBOX_KIND = "create_task" as const;

/** Durable outbox payload for queued task creation mutations (`"create_task"`). */
export interface CreateTaskMutationPayload {
  readonly title: string;
  readonly roomId?: number | null;
  readonly createdAt?: string;
}
