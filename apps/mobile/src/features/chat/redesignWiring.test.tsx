import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createAnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import type { RoomRow } from "@/api";

const asyncStorageMap = new Map<string, string>();
vi.mock("@react-native-async-storage/async-storage", () => ({
  default: {
    getItem: vi.fn(async (key: string) => asyncStorageMap.get(key) ?? null),
    setItem: vi.fn(async (key: string, value: string) => {
      asyncStorageMap.set(key, value);
    }),
    removeItem: vi.fn(async (key: string) => {
      asyncStorageMap.delete(key);
    }),
  },
}));

vi.mock("@/push/native", () => ({
  clearAnswerPeekHistory: vi.fn(),
  recordAnswerPeek: vi.fn(),
  shouldSuppressForegroundPushForRoom: vi.fn(() => false),
}));

const { NEW_THREAD_DRAFT_PREFS_KEY, deriveNewThreadTitle, loadNewThreadDraftPrefs, projectLabelFromPath, saveNewThreadDraftPrefs } =
  await import("./newThreadPrefs");
const { answerPeekStore, clearAnswerPeekTracking, notifyBackgroundRoomAnswers, setActiveAnswerPeekRoom } =
  await import("@/state/answerPeek");

const mobileRoot = resolve(import.meta.dirname, "../../..");

function readSrc(relPath: string): string {
  return readFileSync(resolve(mobileRoot, relPath), "utf8");
}

function makeRoom(overrides: Partial<RoomRow> & { id: number; name: string }): RoomRow {
  return {
    active: true,
    busy: false,
    needs: 0,
    project: null,
    unread: 0,
    ...overrides,
  };
}

describe("newThreadPrefs helpers", () => {
  afterEach(() => {
    asyncStorageMap.clear();
  });

  it("derives compact thread title from first non-empty line with 60-char cap and fallback", () => {
    expect(deriveNewThreadTitle("   \n  Fix login redirect loop\nMore details")).toBe("Fix login redirect loop");
    expect(deriveNewThreadTitle("   \n  ")).toBe("New thread");
    const longLine = "a".repeat(80);
    expect(deriveNewThreadTitle(longLine)).toBe("a".repeat(60));
  });

  it("round-trips draft prefs via AsyncStorage and handles malformed JSON safely", async () => {
    await saveNewThreadDraftPrefs({ projectPath: "/repo/app", deviceId: "workstation", worktree: true });
    expect(await loadNewThreadDraftPrefs()).toEqual({
      projectPath: "/repo/app",
      deviceId: "workstation",
      worktree: true,
    });
    asyncStorageMap.set(NEW_THREAD_DRAFT_PREFS_KEY, "{broken-json");
    expect(await loadNewThreadDraftPrefs()).toEqual({
      projectPath: null,
      deviceId: null,
      worktree: false,
    });
  });

  it("formats last path segment for the project pill", () => {
    expect(projectLabelFromPath("/workspace/services/api/")).toBe("api");
    expect(projectLabelFromPath("/workspace/services/api", "Payments API")).toBe("Payments API");
    expect(projectLabelFromPath(null)).toBeNull();
  });
});

describe("answerPeekStore background notifications", () => {
  afterEach(() => {
    clearAnswerPeekTracking();
  });

  it("seeds initial room watermarks silently and emits AnswerPeekEvent for background replies", () => {
    const initial = [
      makeRoom({ id: 1, name: "Main", lastId: 10, last: "hi", lastMine: false, unread: 0 }),
      makeRoom({ id: 42, name: "API fixes", lastId: 20, last: "working", lastMine: true, unread: 0 }),
    ];
    expect(notifyBackgroundRoomAnswers(initial, 1_000)).toBeNull();
    setActiveAnswerPeekRoom(1);

    const updated = [
      makeRoom({ id: 1, name: "Main", lastId: 11, last: "active reply", lastMine: false, unread: 1 }),
      makeRoom({ id: 42, name: "API fixes", lastId: 21, last: "All checks passed", lastMine: false, unread: 1 }),
    ];
    const emitted = notifyBackgroundRoomAnswers(updated, 2_000);
    expect(emitted).toEqual(
      createAnswerPeekEvent({
        activeRoomId: 1,
        incomingRoomId: 42,
        roomTitle: "API fixes",
        preview: "All checks passed",
        messageId: 21,
        nowMs: 2_000,
      }),
    );
    expect(answerPeekStore.getState().event).toEqual(emitted);

    // Focusing the room dismisses its active peek banner.
    setActiveAnswerPeekRoom(42);
    expect(answerPeekStore.getState().event).toBeNull();
  });
});

describe("end-to-end redesign wiring contracts", () => {
  it("HomeScreen + sheet offers New thread as primary action navigating with newThread: true", () => {
    const src = readSrc("src/features/team/HomeScreen.tsx");
    const threadIdx = src.indexOf('testID="new-chat-thread"');
    const channelIdx = src.indexOf('testID="new-chat-channel"');
    expect(threadIdx).toBeGreaterThan(-1);
    expect(threadIdx).toBeLessThan(channelIdx);
    expect(src).toContain('navigation.navigate("Chat", { newThread: true, spaceId: space ?? undefined, autoFocus: true })');
  });

  it("queries.ts routes non-Main picker reads/writes to /api/rooms/{id}/picker", () => {
    const src = readSrc("src/state/queries.ts");
    expect(src).toContain("api.http.get<PickerPage>(`/api/rooms/${room}/picker`");
    expect(src).toContain("api.http.put<PickerPage>(`/api/rooms/${room}/picker`, change)");
    expect(src).toContain("isUnsupportedRoomPickerRoute");
  });

  it("Composer keeps + New bot reachable even with zero matching mentions", () => {
    const src = readSrc("src/features/chat/Composer.tsx");
    expect(src).toContain("{typing && (mentions.length > 0 || onInviteOutside || onNewBot) && (");
    expect(src).toContain("onNewBot={onNewBot}");
  });

  it("RuntimeSheet and ModelPicker wire Add models paths and device-follows-model move", () => {
    const runtimeSrc = readSrc("src/features/ember/RuntimeSheet.tsx");
    const pickerSrc = readSrc("src/features/ember/ModelPicker.tsx");
    expect(runtimeSrc).toContain("onAddModelsPath={");
    expect(runtimeSrc).toContain("currentDevice={currentDevice}");
    expect(runtimeSrc).toContain("isRunningThread={!isDraftMode && isRunningThread}");
    expect(runtimeSrc).toContain("/api/threads/${room}/move-device");
    expect(pickerSrc).toContain("onMoveDevice?: (nextDevice: string) => Promise<void> | void;");
    expect(pickerSrc).toContain("Promise.resolve(onMoveDevice(toDevice))");
  });

  it("ChatScreen wires newThread -> api.threads.create, plugin-gated LazyAgentsHatchBotSheet, MoveDeviceSheet, Phase3Blocks, and scheduled send", () => {
    const chatSrc = readSrc("src/features/chat/ChatScreen.tsx");
    expect(chatSrc).toContain("api.threads");
    expect(chatSrc).toContain(".create(req)");
    expect(chatSrc).toContain("<LazyAgentsHatchBotSheet");
    expect(chatSrc).toContain("<MoveDeviceSheet");
    expect(chatSrc).toContain("onNewBot={emberLiteActive || !agentsEnabled ? undefined : () => setHatchBotOpen(true)}");
    expect(chatSrc).toContain("onActionPrompt={handleActionPrompt}");
    expect(chatSrc).toContain("/api/messages/${messageId}/actions/");
    expect(chatSrc).toContain("onPressMemoryAttribution={handlePressMemoryAttribution}");
    expect(chatSrc).toContain("/api/rooms/${room}/scheduled");
    expect(chatSrc).toContain("/api/scheduled/${id}");
    expect(chatSrc).toContain("onScheduleSend={isNewThread || emberLiteActive ? undefined : handleScheduleSend}");
    expect(chatSrc).toContain("scheduledMessages={scheduledMessages}");
    expect(chatSrc).toContain("onCancelScheduled={handleCancelScheduled}");
    expect(chatSrc).toContain("onSendWithMode={isNewThread || emberLiteActive ? undefined : handleSendWithMode}");
    expect(chatSrc).toContain("onPressDevice={room > 1 ? () => setMoveDeviceOpen(true) : undefined}");
  });

  it("MessageList forwards Welcome 3-pill props and recalledFrom / Phase3Blocks callbacks", () => {
    const listSrc = readSrc("src/features/chat/MessageList.tsx");
    expect(listSrc).toContain("projectName={props.projectName}");
    expect(listSrc).toContain("onPickProject={props.onPickProject}");
    expect(listSrc).toContain("onPickDevice={props.onPickDevice}");
    expect(listSrc).toContain("onToggleWorktree={props.onToggleWorktree}");
    expect(listSrc).toContain("recalledFrom={msg.recalledFrom}");
    expect(listSrc).toContain("onActionPrompt={onActionPrompt}");
    expect(listSrc).toContain("onConnectHatchedBot={onConnectHatchedBot}");
    expect(listSrc).toContain("onOpenHatchedBotChat={onOpenHatchedBotChat}");
    expect(listSrc).toContain("onDismissHatchedBot={onDismissHatchedBot}");
  });

  it("App.tsx mounts AnswerPeekBanner at root overlay level", () => {
    const appSrc = readSrc("App.tsx");
    expect(appSrc).toContain('import { AnswerPeekBanner } from "@/features/chat/AnswerPeekBanner";');
    expect(appSrc).toContain("<AnswerPeekBanner");
    expect(appSrc).toContain("answerPeekStore");
  });
});
