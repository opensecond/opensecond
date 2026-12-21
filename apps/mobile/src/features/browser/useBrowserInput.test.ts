import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserInput } from "@/api";

interface Options {
  mutationFn: (input: BrowserInput) => Promise<unknown>;
  onSettled: () => unknown;
}

const mock = vi.hoisted(() => ({ input: vi.fn(), invalidate: vi.fn(async () => undefined) }));

vi.mock("@tanstack/react-query", () => ({
  QueryClient: class {},
  useMutation: (options: Options) => options,
  useQueryClient: () => ({ invalidateQueries: mock.invalidate }),
}));
vi.mock("@/services", () => ({ api: { browser: { input: mock.input } } }));
vi.mock("@/state/query", () => ({ queryKeys: { allStates: ["state"] } }));

const { useBrowserInput } = await import("./useBrowserInput");

describe("your input to the browser", () => {
  beforeEach(() => vi.clearAllMocks());

  it("gives it back in one call, with no takeover first, then reads the state again", async () => {
    mock.input.mockResolvedValue({ control: "agent" });
    const { mutationFn, onSettled } = useBrowserInput() as unknown as Options;
    await mutationFn({ kind: "handback" });
    await onSettled();
    expect(mock.input.mock.calls).toEqual([[{ kind: "handback" }]]);
    expect(mock.invalidate).toHaveBeenCalledWith({ queryKey: ["state"] });
  });

  it("fails on a refusal that comes inside the browser's state", async () => {
    mock.input.mockResolvedValue({ control: "agent", error: "Take over first" });
    const { mutationFn } = useBrowserInput() as unknown as Options;
    await expect(mutationFn({ kind: "reload" })).rejects.toThrow("Take over first");
  });
});
