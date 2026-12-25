import { Pressable, StyleSheet, View } from "react-native";
import type { Decision, TaskStatus } from "@/api";
import { useTheme } from "@/theme";
import { TeammateAvatar, Text } from "@/ui";
import { castRoleFor } from "@/ui/cast";

export interface IssueCardBlockData {
  taskId: number;
  key: string;
  title: string;
  body?: string | null;
  status: TaskStatus;
  assigneeAgentId?: string | null;
  agentName?: string | null;
  threadRoom?: number | null;
  channelId?: number | null;
  isRunning?: boolean | null;
  decision?: Decision | null;
}

export interface IssueListItemData {
  taskId: number;
  key: string;
  title: string;
  status: TaskStatus;
  assigneeAgentId?: string | null;
  agentName?: string | null;
  threadRoom?: number | null;
  channelId?: number | null;
  isRunning?: boolean | null;
}

export interface IssueListBlockData {
  title?: string | null;
  items: readonly IssueListItemData[];
}

export interface IssueDuplicateBlockData {
  candidateText: string;
  existingTaskId: number;
  existingKey: string;
  existingTitle: string;
  existingStatus: TaskStatus;
  existingAssigneeAgentId?: string | null;
  existingAgentName?: string | null;
  existingThreadRoom?: number | null;
  sourceRoomId?: number | null;
  sourceMessageId?: number | null;
  resolvedAction?: string | null;
  createdTaskId?: number | null;
  createdKey?: string | null;
}

function statusMeta(
  status: TaskStatus,
  isRunning: boolean | null | undefined,
  warm: ReturnType<typeof useTheme>["warm"],
  colors: ReturnType<typeof useTheme>["colors"],
): { dot: string; label: string; text: string } {
  if (status === "waiting") return { dot: warm.ringNeeds ?? warm.sun, label: "needs you", text: warm.waitingInk };
  if (status === "working" && isRunning === true) {
    return { dot: warm.ringMoving ?? warm.okDot, label: "working", text: colors.textSecondary };
  }
  if (status === "working") {
    return { dot: warm.ringUpNext ?? colors.borderHeavy, label: "paused", text: colors.textSecondary };
  }
  if (status === "done") return { dot: colors.textTertiary, label: "done", text: colors.textTertiary };
  if (status === "canceled") return { dot: colors.textTertiary, label: "archived", text: colors.textTertiary };
  return { dot: warm.ringUpNext ?? colors.borderHeavy, label: "up next", text: colors.textSecondary };
}

export interface IssueCardBlockViewProps {
  block: IssueCardBlockData;
  onOpen?: (taskId: number, key: string, threadRoom: number | null) => void;
  onPickOption?: (taskId: number, threadRoom: number | null, choice: string) => void;
}

/** Inline issue card rendered inside `# issues` and source chats. */
export function IssueCardBlockView({ block, onOpen, onPickOption }: IssueCardBlockViewProps) {
  const { colors, warm } = useTheme();
  const meta = statusMeta(block.status, block.isRunning, warm, colors);
  const role = castRoleFor({ id: block.assigneeAgentId ?? "main", name: block.agentName ?? "Main" });
  const options =
    block.status === "waiting" && block.decision?.options?.length ? block.decision.options : block.status === "waiting" ? ["Done"] : [];
  const recommended = block.decision?.recommend ?? 0;

  return (
    <View
      testID={`issue-card-${block.taskId}`}
      style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}
    >
      <Pressable
        onPress={onOpen ? () => onOpen(block.taskId, block.key, block.threadRoom ?? null) : undefined}
        accessibilityRole={onOpen ? "button" : undefined}
        accessibilityLabel={`${block.key}, ${meta.label}, ${block.title}`}
        style={({ pressed }) => [pressed && onOpen && styles.pressed]}
      >
        <View style={styles.metaRow}>
          <View style={[styles.dot, { backgroundColor: meta.dot }]} />
          <Text numberOfLines={1} style={[styles.metaText, { color: meta.text }]}>
            {`${block.key}, ${meta.label}`}
          </Text>
          <TeammateAvatar role={role} name={block.agentName ?? "Main"} size={28} />
        </View>
        <Text style={[styles.title, { color: colors.text }]}>{block.title}</Text>
        {block.decision?.question?.trim() || block.body?.trim() ? (
          <Text style={[styles.body, { color: colors.textSecondary }]}>
            {block.status === "waiting" && block.decision?.question?.trim() ? block.decision.question.trim() : block.body?.trim()}
          </Text>
        ) : null}
      </Pressable>
      {options.length > 0 && onPickOption ? (
        <View style={styles.btnRow}>
          {options.map((opt, idx) => {
            const primary = idx === recommended;
            return (
              <Pressable
                key={opt}
                testID={`issue-card-opt-${block.taskId}-${idx}`}
                onPress={() => onPickOption(block.taskId, block.threadRoom ?? null, opt)}
                accessibilityRole="button"
                accessibilityLabel={opt}
                style={({ pressed }) => [
                  styles.pill,
                  {
                    backgroundColor: primary ? (pressed ? warm.sunPressed : warm.sun) : colors.surfaceL2,
                    borderColor: primary ? "transparent" : colors.borderDefault,
                  },
                ]}
              >
                <Text numberOfLines={1} style={[styles.pillText, { color: primary ? warm.sunInk : colors.text }]}>
                  {opt}
                </Text>
              </Pressable>
            );
          })}
        </View>
      ) : null}
    </View>
  );
}

export interface IssueListBlockViewProps {
  block: IssueListBlockData;
  onOpen?: (taskId: number, key: string, threadRoom: number | null) => void;
}

/** Inline list of issues rendered in `# issues`. */
export function IssueListBlockView({ block, onOpen }: IssueListBlockViewProps) {
  const { colors, warm } = useTheme();
  return (
    <View testID="issue-list-block" style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}>
      {block.items.map((item, idx) => {
        const meta = statusMeta(item.status, item.isRunning, warm, colors);
        const role = castRoleFor({ id: item.assigneeAgentId ?? "main", name: item.agentName ?? "Main" });
        return (
          <Pressable
            key={`${item.taskId}-${idx}`}
            testID={`issue-list-item-${item.taskId}`}
            onPress={onOpen ? () => onOpen(item.taskId, item.key, item.threadRoom ?? null) : undefined}
            accessibilityRole={onOpen ? "button" : undefined}
            accessibilityLabel={`${item.title}, ${item.key}, ${meta.label}`}
            style={({ pressed }) => [
              styles.listRow,
              idx > 0 && { borderTopWidth: 1, borderTopColor: colors.borderDefault },
              pressed && onOpen && styles.pressed,
            ]}
          >
            <View style={[styles.listDot, { backgroundColor: meta.dot }]} />
            <View style={styles.listCopy}>
              <Text numberOfLines={1} style={[styles.listTitle, { color: colors.text }]}>
                {item.title}
              </Text>
              <Text numberOfLines={1} style={[styles.listSub, { color: colors.textSecondary }]}>
                {`${item.key}, ${meta.label}`}
              </Text>
            </View>
            <TeammateAvatar role={role} name={item.agentName ?? "Main"} size={30} />
          </Pressable>
        );
      })}
    </View>
  );
}

export interface IssueDuplicateBlockViewProps {
  messageId: number;
  block: IssueDuplicateBlockData;
  onResolve?: (messageId: number, action: "merge" | "create_new") => void;
}

/** Inline duplicate-check prompt rendered in `# issues`. */
export function IssueDuplicateBlockView({ messageId, block, onResolve }: IssueDuplicateBlockViewProps) {
  const { colors, warm } = useTheme();
  const settled = Boolean(block.resolvedAction);
  return (
    <View
      testID={`issue-duplicate-${messageId}`}
      style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}
    >
      <Text style={[styles.metaText, { color: warm.waitingInk }]}>{`Matches ${block.existingKey}`}</Text>
      <Text style={[styles.title, { color: colors.text }]}>{block.existingTitle}</Text>
      {settled ? (
        <Text style={[styles.body, { color: colors.textSecondary }]}>
          {block.resolvedAction === "merged"
            ? `Added to ${block.existingKey}.`
            : block.createdKey
              ? `Created ${block.createdKey}.`
              : "Created a new issue."}
        </Text>
      ) : onResolve ? (
        <View style={styles.btnRow}>
          <Pressable
            testID={`issue-dup-same-${messageId}`}
            onPress={() => onResolve(messageId, "merge")}
            accessibilityRole="button"
            accessibilityLabel="Same thing"
            style={({ pressed }) => [styles.pill, { backgroundColor: pressed ? warm.sunPressed : warm.sun, borderColor: "transparent" }]}
          >
            <Text style={[styles.pillText, { color: warm.sunInk }]}>Same thing</Text>
          </Pressable>
          <Pressable
            testID={`issue-dup-new-${messageId}`}
            onPress={() => onResolve(messageId, "create_new")}
            accessibilityRole="button"
            accessibilityLabel="It is new"
            style={({ pressed }) => [
              styles.pill,
              { backgroundColor: pressed ? colors.surfaceL3 : colors.surfaceL2, borderColor: colors.borderDefault },
            ]}
          >
            <Text style={[styles.pillText, { color: colors.text }]}>It is new</Text>
          </Pressable>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  card: { borderWidth: 1, borderRadius: 20, paddingHorizontal: 16, paddingVertical: 14, gap: 4 },
  pressed: { opacity: 0.72 },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 7 },
  dot: { width: 9, height: 9, borderRadius: 4.5 },
  metaText: { flex: 1, fontSize: 13, lineHeight: 17, fontWeight: "600" },
  title: { fontSize: 17, lineHeight: 22, fontWeight: "600", letterSpacing: -0.3, marginTop: 2 },
  body: { fontSize: 15, lineHeight: 21, marginTop: 2 },
  btnRow: { flexDirection: "row", gap: 8, marginTop: 12 },
  pill: { flex: 1, height: 44, borderRadius: 999, borderWidth: 1, alignItems: "center", justifyContent: "center", paddingHorizontal: 14 },
  pillText: { fontSize: 15, lineHeight: 19, fontWeight: "600" },
  listRow: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 50, paddingVertical: 8 },
  listDot: { width: 10, height: 10, borderRadius: 5 },
  listCopy: { flex: 1, minWidth: 0 },
  listTitle: { fontSize: 15.5, lineHeight: 20, fontWeight: "600" },
  listSub: { fontSize: 13, lineHeight: 17, marginTop: 1 },
});
