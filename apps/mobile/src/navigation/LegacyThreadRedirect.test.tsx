import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondState } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const effects: (() => void)[] = [];
let mockStateData: OpenSecondState | undefined;
const setRoom = vi.fn();
const threadsGet = vi.fn();
const tasksGet = vi.fn();

vi.mock("react", async (orig) => {
  const mod = await orig<typeof import("react")>();
  return {
    ...mod,
    useEffect: (fn: () => void) => {
      effects.push(fn);
    },
    useState: <T,>(initial: T): [T, (value: T | ((prev: T) => T)) => void] => [initial, vi.fn()],
  };
});

vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: mockStateData }),
}));

vi.mock("@/services", () => ({
  api: {
    threads: { get: (...args: unknown[]) => threadsGet(...args) },
    tasks: { get: (...args: unknown[]) => tasksGet(...args) },
  },
  prefsStore: {
    getState: () => ({ setRoom }),
  },
}));

vi.mock("@/log", () => ({
  inBackground: (promise: Promise<unknown>) => promise,
}));

vi.mock("@/ui", () => ({
  Loading: ({ label }: { label?: string }) => <div data-loading="true">{label}</div>,
  ErrorState: ({ message }: { message: string }) => <div data-error="true">{message}</div>,
}));

const { SessionRedirectScreen, TaskRedirectScreen } = await import("./LegacyThreadRedirect");

beforeEach(() => {
  effects.length = 0;
  mockStateData = undefined;
  setRoom.mockReset();
  threadsGet.mockReset();
  tasksGet.mockReset();
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("LegacyThreadRedirect (mobile)", () => {
  it("redirects TaskRedirectScreen synchronously from cached state", () => {
    mockStateData = {
      room: 1,
      rooms: [],
      on: true,
      busy: false,
      unread: false,
      pending: 0,
      chat: [],
      earlier: false,
      push: false,
      checkins: [],
      did: [],
      issues: [{ id: 42, title: "Cached", threadRoom: 77 } as NonNullable<OpenSecondState["issues"]>[number]],
    };
    const replace = vi.fn();
    renderToStaticMarkup(<TaskRedirectScreen route={{ key: "k", name: "Task", params: { id: 42 } }} navigation={{ replace } as never} />);
    effects.forEach((fn) => fn());
    expect(setRoom).toHaveBeenCalledWith(77);
    expect(replace).toHaveBeenCalledWith("Chat", { room: 77 });
    expect(threadsGet).not.toHaveBeenCalled();
  });

  it("fetches canonical thread room for uncached TaskRedirectScreen", async () => {
    threadsGet.mockResolvedValue({ id: 88 });
    const replace = vi.fn();
    renderToStaticMarkup(<TaskRedirectScreen route={{ key: "k", name: "Task", params: { id: 43 } }} navigation={{ replace } as never} />);
    effects.forEach((fn) => fn());
    await flush();
    expect(threadsGet).toHaveBeenCalledWith("task:43");
    expect(setRoom).toHaveBeenCalledWith(88);
    expect(replace).toHaveBeenCalledWith("Chat", { room: 88 });
  });

  it("redirects SessionRedirectScreen synchronously from cached state", () => {
    mockStateData = {
      room: 1,
      rooms: [],
      on: true,
      busy: false,
      unread: false,
      pending: 0,
      chat: [],
      earlier: false,
      push: false,
      checkins: [],
      did: [],
      sessions: [{ id: "r-99", title: "Live", threadRoom: 91 } as NonNullable<OpenSecondState["sessions"]>[number]],
    };
    const replace = vi.fn();
    renderToStaticMarkup(
      <SessionRedirectScreen route={{ key: "k", name: "Session", params: { id: "r-99" } }} navigation={{ replace } as never} />,
    );
    effects.forEach((fn) => fn());
    expect(setRoom).toHaveBeenCalledWith(91);
    expect(replace).toHaveBeenCalledWith("Chat", { room: 91 });
    expect(threadsGet).not.toHaveBeenCalled();
  });

  it("fetches canonical thread room for uncached SessionRedirectScreen", async () => {
    threadsGet.mockResolvedValue({ id: 92 });
    const replace = vi.fn();
    renderToStaticMarkup(
      <SessionRedirectScreen route={{ key: "k", name: "Session", params: { id: "r-100" } }} navigation={{ replace } as never} />,
    );
    effects.forEach((fn) => fn());
    await flush();
    expect(threadsGet).toHaveBeenCalledWith("session:r-100");
    expect(setRoom).toHaveBeenCalledWith(92);
    expect(replace).toHaveBeenCalledWith("Chat", { room: 92 });
  });
});
