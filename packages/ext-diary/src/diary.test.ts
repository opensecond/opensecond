import type { Note, NoteSave, NoteSaved, NotesPage } from "@opensecond/api-types";
import {
  HOST_HTTP_TOKEN,
  ManifestValidationError,
  createClientKernel,
  validateClientManifest,
  type HostHttpClient,
  type HostHttpOptions,
} from "@opensecond/client-kernel";
import { describe, expect, it, vi } from "vitest";
import {
  DIARY_ASSISTANT_AUTHOR,
  DIARY_MAX_NOTE_LENGTH,
  DIARY_OWNER_AUTHOR,
  DIARY_PLUGIN_ID,
  DIARY_ROUTE_ID,
  QUICK_NOTE_ROUTE_ID,
  countDiaryNotesByAuthor,
  createDiaryClient,
  createDiaryExtension,
  createDiaryManifest,
  createDiaryNotesStore,
  diaryNoteOverLimit,
  extractDiaryNotePreview,
  extractDiaryNoteTitle,
  isAssistantDiaryNote,
  isNonEmptyDiaryNote,
  sortDiaryNotesNewestFirst,
  trimDiaryNoteText,
} from "./index";

function makeNote(overrides?: Partial<Note>): Note {
  return {
    uid: "note-0001",
    who: DIARY_OWNER_AUTHOR,
    day: "2026-12-28",
    at: "2026-12-28T09:00:00.000Z",
    text: "Morning walk\nPicked up coffee on the way back.",
    created: "2026-12-28T09:00:00.000Z",
    updated: "2026-12-28T09:00:00.000Z",
    ...overrides,
  };
}

function makeMockHttp() {
  const get = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const post = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const put = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const patch = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const del = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const http: HostHttpClient = {
    get: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? get(path) : get(path, options)) as Promise<T>,
    post: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? post(path, body) : post(path, body, options)) as Promise<T>,
    put: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? put(path, body) : put(path, body, options)) as Promise<T>,
    patch: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? patch(path, body) : patch(path, body, options)) as Promise<T>,
    delete: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? del(path) : del(path, options)) as Promise<T>,
  };
  return { http, get, post, put, patch, del };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

describe("manifest", () => {
  it("produces a valid default Diary manifest and merges overrides without mutating defaults", () => {
    const manifest = createDiaryManifest();
    expect(manifest).toEqual({
      id: "diary",
      name: "Diary",
      version: "0.1.0",
      description: "Personal notes, quick capture, and daily diary entries.",
      capabilities: ["ui_slots", "lifecycle", "services", "events", "routes", "storage"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createDiaryManifest({
      platforms: ["mobile"],
      capabilities: ["ui_slots", "events", "events", "routes"],
      routes: [
        { routeId: DIARY_ROUTE_ID, title: "Diary" },
        { routeId: QUICK_NOTE_ROUTE_ID, title: "Quick note", presentation: "modal" },
      ],
      defaultEnabled: false,
      serverManaged: true,
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "events", "routes"]);
    expect(customized.platforms).toEqual(["mobile"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(createDiaryManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events", "routes", "storage"]);

    expect(() =>
      createDiaryManifest({
        capabilities: ["lifecycle"],
        routes: [{ routeId: DIARY_ROUTE_ID, title: "Diary" }],
      }),
    ).toThrow(ManifestValidationError);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods, paths, bodies, and signals", async () => {
    const page: NotesPage = { notes: [makeNote()] };
    const payload: NoteSave = { uid: "note-0002", text: "Evening reflection", at: "2026-12-28T20:00:00.000Z" };
    const saved: NoteSaved = { ok: true, note: makeNote({ uid: payload.uid, text: payload.text, at: payload.at ?? "" }) };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(page);
    post.mockResolvedValueOnce(saved);

    const client = createDiaryClient(http);
    const controller = new AbortController();

    await expect(client.list()).resolves.toEqual(page);
    await expect(client.list(controller.signal)).resolves.toEqual(page);
    await expect(client.save(payload)).resolves.toEqual(saved);

    expect(get).toHaveBeenNthCalledWith(1, "/api/notes");
    expect(get).toHaveBeenNthCalledWith(2, "/api/notes", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/notes", payload);
  });
});

describe("model", () => {
  it("trims Unicode whitespace like Rust str::trim and validates non-empty/limit checks", () => {
    expect(trimDiaryNoteText("\u00A0 hello \u2003\n")).toBe("hello");
    expect(trimDiaryNoteText("\uFEFFkept")).toBe("\uFEFFkept");
    expect(isNonEmptyDiaryNote("   \n\t\u00A0  ")).toBe(false);
    expect(isNonEmptyDiaryNote("note")).toBe(true);
    expect(diaryNoteOverLimit("a".repeat(DIARY_MAX_NOTE_LENGTH))).toBeNull();
    expect(diaryNoteOverLimit(`  ${"a".repeat(DIARY_MAX_NOTE_LENGTH)}  `)).toBeNull();
    expect(diaryNoteOverLimit("a".repeat(DIARY_MAX_NOTE_LENGTH + 3))).toBe(3);
  });

  it("extracts titles and single-line previews with scalar clipping", () => {
    expect(extractDiaryNoteTitle({ text: "\n  First line  \nSecond line" })).toBe("First line");
    expect(extractDiaryNoteTitle({ text: "   \n\t  " })).toBe("");
    expect(extractDiaryNoteTitle({ text: "Hello world" }, 0)).toBe("");
    expect(extractDiaryNoteTitle({ text: "Hello world" }, 1)).toBe("…");
    expect(extractDiaryNoteTitle({ text: "Hello world" }, 6)).toBe("Hello…");
    expect(extractDiaryNotePreview({ text: "  Line one\n\n\tline   two  " })).toBe("Line one line two");
    expect(extractDiaryNotePreview({ text: "abcdefg" }, 5)).toBe("abcd…");
  });

  it("sorts newest first without mutating input and counts authors accurately", () => {
    const a = makeNote({ uid: "b", at: "2026-12-28T09:00:00.000Z", who: DIARY_OWNER_AUTHOR });
    const b = makeNote({ uid: "a", at: "2026-12-28T09:00:00.000Z", who: DIARY_ASSISTANT_AUTHOR });
    const c = makeNote({ uid: "c", at: "2026-12-28T11:00:00.000Z", who: "guest" });
    const input = [a, b, c];

    expect(sortDiaryNotesNewestFirst(input).map((n) => n.uid)).toEqual(["c", "a", "b"]);
    expect(input.map((n) => n.uid)).toEqual(["b", "a", "c"]);
    expect(isAssistantDiaryNote(b)).toBe(true);
    expect(isAssistantDiaryNote(a)).toBe(false);
    expect(countDiaryNotesByAuthor(input)).toEqual({ total: 3, owner: 1, assistant: 1 });
  });
});

describe("store", () => {
  it("deduplicates concurrent refreshes and marks empty responses as loaded", async () => {
    const firstDeferred = deferred<NotesPage>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createDiaryNotesStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(true);

    const p1 = store.refresh();
    const p2 = store.refresh(http);
    expect(p1).toBe(p2);
    expect(store.shouldFetch(http)).toBe(false);
    expect(get).toHaveBeenCalledTimes(1);

    firstDeferred.resolve({ notes: [] });
    await p1;

    expect(store.getSnapshot()).toEqual({ notes: [], loaded: true, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createDiaryNotesStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<NotesPage>();
    const clientBDeferred = deferred<NotesPage>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createDiaryNotesStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const noteB = makeNote({ uid: "note-b", text: "From server B" });
    clientBDeferred.resolve({ notes: [noteB] });
    await refreshB;
    expect(store.getSnapshot().notes).toEqual([noteB]);

    clientADeferred.resolve({ notes: [makeNote({ uid: "note-a", text: "Stale from A" })] });
    await refreshA;
    expect(store.getSnapshot()).toEqual({ notes: [noteB], loaded: true, loading: false, error: null });
  });

  it("supports immutable upsertNote/removeNote and prevents older in-flight refreshes from overwriting local edits", async () => {
    const firstDeferred = deferred<NotesPage>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createDiaryNotesStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    const pending = store.refresh();
    const newer = makeNote({ uid: "note-local", at: "2026-12-28T15:00:00.000Z", text: "Local edit" });
    store.upsertNote(newer);
    expect(store.getSnapshot().notes).toEqual([newer]);
    expect(store.getSnapshot().loaded).toBe(true);

    const edited = { ...newer, text: "Updated edit" };
    store.upsertNote(edited);
    expect(store.getSnapshot().notes).toEqual([edited]);

    firstDeferred.resolve({ notes: [makeNote({ uid: "note-old", text: "Old snapshot" })] });
    await pending;
    expect(store.getSnapshot()).toEqual({ notes: [edited], loaded: true, loading: false, error: null });

    const callsBeforeNoopRemove = listener.mock.calls.length;
    store.removeNote("missing-uid");
    expect(listener).toHaveBeenCalledTimes(callsBeforeNoopRemove);

    store.removeNote(edited.uid);
    expect(store.getSnapshot().notes).toEqual([]);
  });

  it("records errors for Error rejections, non-Error rejections, and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Offline"))
      .mockRejectedValueOnce("unexpected")
      .mockImplementationOnce(() => {
        throw new Error("Sync failure");
      });

    const store = createDiaryNotesStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: "Offline" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: "Failed to load Diary notes" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: "Sync failure" });
  });

  it("invalidates both resolving and rejecting in-flight refreshes on reset", async () => {
    const first = deferred<NotesPage>();
    const second = deferred<NotesPage>();
    const third = deferred<NotesPage>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createDiaryNotesStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve({ notes: [makeNote({ uid: "stale-1" })] });
    await p1;
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: true, error: null });

    const freshNote = makeNote({ uid: "fresh-1" });
    third.resolve({ notes: [freshNote] });
    await p3;
    expect(store.getSnapshot()).toEqual({ notes: [freshNote], loaded: true, loading: false, error: null });
  });
});

describe("createDiaryExtension kernel integration", () => {
  it("registers slots and both routes, forwards lifecycle hooks, refreshes on diary events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const note1 = makeNote({ uid: "n1" });
    const note2 = makeNote({ uid: "n2" });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce({ notes: [note1] }).mockResolvedValueOnce({ notes: [note2] });

    const events: string[] = [];
    const store = createDiaryNotesStore();
    const slotComponent = { name: "DiarySidebar" };
    const diaryScreen = { name: "DiaryScreen" };
    const quickNoteScreen = { name: "QuickNoteScreen" };

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createDiaryExtension({
      manifest: {
        uiSlots: [{ slot: "sidebar_section", slotId: "diary-notes", title: "Diary", priority: 70 }],
        routes: [
          { routeId: DIARY_ROUTE_ID, title: "Diary", presentation: "screen" },
          { routeId: QUICK_NOTE_ROUTE_ID, title: "Quick note", presentation: "modal" },
        ],
      },
      store,
      slots: [{ slotId: "diary-notes", loader: () => Promise.resolve({ default: slotComponent }) }],
      routeLoaders: {
        [DIARY_ROUTE_ID]: () => Promise.resolve({ default: diaryScreen }),
        [QUICK_NOTE_ROUTE_ID]: () => Promise.resolve({ default: quickNoteScreen }),
      },
      onBoot: () => {
        events.push("boot");
      },
      onForeground: () => {
        events.push("foreground");
      },
      onBackground: () => {
        events.push("background");
      },
      onNetworkChange: (_ctx, event) => {
        events.push(`network:${event.online}`);
      },
      onServerChange: () => {
        events.push(`server_change:${store.getSnapshot().notes.length}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getSnapshot().notes.length}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);

    const slots = kernel.resolveSlots("sidebar_section");
    expect(slots).toHaveLength(1);
    expect(await slots[0]?.loader()).toEqual({ default: slotComponent });

    const diaryRoute = kernel.resolveRoute(DIARY_ROUTE_ID);
    const quickNoteRoute = kernel.resolveRoute(QUICK_NOTE_ROUTE_ID);
    expect(await diaryRoute?.loader()).toEqual({ default: diaryScreen });
    expect(await quickNoteRoute?.loader()).toEqual({ default: quickNoteScreen });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    await kernel.dispatchLifecycle({ type: "background" });
    await kernel.dispatchLifecycle({ type: "network_change", online: true, link: "wifi" });
    expect(events).toEqual(["boot", "foreground", "background", "network:true"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: DIARY_PLUGIN_ID, topic: "note_saved" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().notes).toEqual([note1]);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ notes: [], loaded: false, loading: false, error: null });
    expect(events[4]).toBe("server_change:0");

    expect(kernel.emitEvent({ pluginId: DIARY_PLUGIN_ID, topic: "note_saved" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().notes).toEqual([note2]);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(events[5]).toBe("sign_out:0");

    expect(kernel.unregisterPlugin(DIARY_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.resolveRoute(DIARY_ROUTE_ID)).toBeUndefined();
    expect(kernel.resolveRoute(QUICK_NOTE_ROUTE_ID)).toBeUndefined();
    expect(kernel.emitEvent({ pluginId: DIARY_PLUGIN_ID, topic: "note_saved" })).toBe(0);
  });

  it("uses custom getHttp when provided and resets owned store on unregister", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    customHttp.get.mockResolvedValueOnce({ notes: [makeNote()] });

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createDiaryExtension({
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: DIARY_PLUGIN_ID, topic: "note_saved" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);

    expect(kernel.unregisterPlugin(DIARY_PLUGIN_ID)).toBe(true);
  });
});
