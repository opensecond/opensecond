import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, OpenSecondApiClient } from "@/api/client.ts";
import { parseDeepLink, parseTeammateImport, teammateImportCode, teammateImportLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ImportTeammateDialog, describeImportProblem, teammateNameFromSlug, teammateRoleFor } from "./ImportTeammateDialog.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

describe("Teammate import links and codes", () => {
  it("parses the website's Import link into a teammate to import", () => {
    expect(parseDeepLink("opensecond://import/teammate/product-friend")).toEqual({
      route: { kind: "connections" },
      importTeammate: "product-friend",
    });
    expect(parseDeepLink("OpenSecond://Import/Teammate/Product-Friend/")?.importTeammate).toBe("product-friend");
    expect(parseDeepLink(teammateImportLink("stale-pr-ci-unblocker"))?.importTeammate).toBe("stale-pr-ci-unblocker");
  });

  it("refuses anything that isn't a teammate's name", () => {
    expect(parseDeepLink("opensecond://import/teammate/")).toBeNull();
    expect(parseDeepLink("opensecond://import/teammate/bad--slug")).toBeNull();
    expect(parseDeepLink("opensecond://import/teammate/-lead")).toBeNull();
    expect(parseDeepLink("opensecond://import/teammate/a%20b")).toBeNull();
    expect(parseDeepLink("opensecond://import/recipe/product-friend")).toBeNull();
    expect(parseDeepLink("opensecond://import/teammate/product-friend/extra")).toBeNull();
    expect(parseDeepLink(`opensecond://import/teammate/${"a".repeat(81)}`)).toBeNull();
  });

  it("reads a pasted import code, link, or (where allowed) a bare name", () => {
    expect(teammateImportCode("product-friend")).toBe("opensecond:teammate/product-friend");
    expect(parseTeammateImport("opensecond:teammate/product-friend")).toBe("product-friend");
    expect(parseTeammateImport("  opensecond:teammate/product-friend \n")).toBe("product-friend");
    expect(parseTeammateImport('"opensecond:teammate/Grant-RFP-Scout"')).toBe("grant-rfp-scout");
    expect(parseTeammateImport("opensecond://import/teammate/product-friend?from=site#x")).toBe("product-friend");
    expect(parseTeammateImport("opensecond:teammate/product-friend/")).toBe("product-friend");
    expect(parseTeammateImport("product-friend")).toBeNull();
    expect(parseTeammateImport("product-friend", { allowBareSlug: true })).toBe("product-friend");
    expect(parseTeammateImport("opensecond:teammate/a/b")).toBeNull();
    expect(parseTeammateImport("opensecond:teammate/")).toBeNull();
    expect(parseTeammateImport("https://example.com/teammate/product-friend", { allowBareSlug: true })).toBeNull();
    expect(parseTeammateImport("opensecond:recipe/product-friend")).toBeNull();
    expect(parseTeammateImport("")).toBeNull();
  });

  it("names and draws a teammate from its slug, the same way every time", () => {
    expect(teammateNameFromSlug("product-friend")).toBe("Product Friend");
    expect(teammateNameFromSlug("grant-rfp-scout")).toBe("Grant Rfp Scout");
    expect(teammateRoleFor("product-friend")).toBe(teammateRoleFor("product-friend"));
    expect(["lead", "coder", "scout", "everyday", "guard"]).toContain(teammateRoleFor("unpaid-invoice-chaser"));
  });

  it("opens the Import window over wherever you are, without navigating", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    store.getState().selectRoom(3);
    expect(store.getState().handleDeepLink("opensecond://import/teammate/product-friend")).toBe(true);
    expect(store.getState().teammateImport).toEqual({ code: "opensecond:teammate/product-friend" });
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    store.getState().closeTeammateImport();
    expect(store.getState().teammateImport).toBeNull();
  });
});

describe("POST /api/teammates/import", () => {
  it("sends only the teammate's name", async () => {
    const calls: Array<{ url: string; method: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok",
      fetchImpl: (input, init) => {
        const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
        calls.push({ url, method: init?.method ?? "GET", body });
        return Promise.resolve(
          new Response(JSON.stringify({ teammate: { id: "product-friend", name: "Product Friend", room: 12 } }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      },
    });
    const res = await client.importTeammate("product-friend");
    expect(calls).toEqual([{ url: "http://127.0.0.1:18990/api/teammates/import", method: "POST", body: { slug: "product-friend" } }]);
    expect(res.teammate?.room).toBe(12);
  });

  it("tells an old server, an unknown teammate and a dropped connection apart", () => {
    expect(describeImportProblem(new ApiError(404, "Not Found"), "Product Friend").kind).toBe("outdated");
    expect(describeImportProblem(new ApiError(405, "Method Not Allowed"), "Product Friend").kind).toBe("outdated");
    expect(describeImportProblem(new ApiError(404, "no such teammate", undefined, "unknown_teammate"), "Product Friend").kind).toBe(
      "unknown",
    );
    expect(describeImportProblem(new ApiError(503, "Unavailable"), "Product Friend").kind).toBe("offline");
    expect(describeImportProblem(new TypeError("Failed to fetch"), "Product Friend").kind).toBe("offline");
    expect(describeImportProblem(new ApiError(500, "Boom"), "Product Friend")).toEqual({ kind: "failed", message: "Boom" });
  });
});

function renderDialog(setup?: (store: ReturnType<typeof createWorkspaceStore>) => void) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  setup?.(store);
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <ImportTeammateDialog />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

function fakeClient(impl: (slug: string) => Promise<unknown>) {
  const importTeammate = vi.fn(impl);
  return { client: { importTeammate } as unknown as OpenSecondApiClient, importTeammate };
}

describe("Import a teammate window", () => {
  it("opens filled in from a link and shows who is coming", () => {
    const store = renderDialog();
    expect(screen.queryByTestId("import-teammate-dialog")).not.toBeInTheDocument();
    act(() => void store.getState().handleDeepLink("opensecond://import/teammate/product-friend"));
    expect(screen.getByTestId("import-teammate-dialog")).toBeInTheDocument();
    expect(screen.getByTestId("import-teammate-code")).toHaveValue("opensecond:teammate/product-friend");
    expect(screen.getByTestId("import-teammate-preview")).toHaveTextContent("Product Friend");
    expect(screen.getByTestId("import-teammate-submit")).toBeEnabled();
  });

  it("takes a pasted code, and says so when it isn't one", () => {
    const store = renderDialog();
    act(() => store.getState().openTeammateImport());
    const field = screen.getByTestId("import-teammate-code");
    expect(field).toHaveValue("");
    expect(screen.getByTestId("import-teammate-submit")).toBeDisabled();

    fireEvent.change(field, { target: { value: "not a code" } });
    expect(screen.getByText(/isn't an import code/)).toBeInTheDocument();
    expect(screen.getByTestId("import-teammate-submit")).toBeDisabled();

    fireEvent.change(field, { target: { value: "opensecond:teammate/grant-rfp-scout" } });
    expect(screen.queryByText(/isn't an import code/)).not.toBeInTheDocument();
    expect(screen.getByTestId("import-teammate-preview")).toHaveTextContent("Grant Rfp Scout");
  });

  it("says plainly when there is no server to import into, and keeps the code", () => {
    const store = renderDialog((s) => s.setState({ connectionMode: "offline" }));
    act(() => store.getState().openTeammateImport("opensecond:teammate/product-friend"));
    fireEvent.click(screen.getByTestId("import-teammate-submit"));
    const problem = screen.getByTestId("import-teammate-problem");
    expect(problem).toHaveAttribute("data-problem", "offline");
    expect(problem).toHaveTextContent("You're offline. Product Friend will be ready to import");
    expect(screen.getByTestId("import-teammate-code")).toHaveValue("opensecond:teammate/product-friend");
    expect(screen.getByTestId("import-teammate-submit")).toHaveTextContent("Try again");
  });

  it("tells you to update a server that doesn't know teammates yet", async () => {
    const { client, importTeammate } = fakeClient(() => Promise.reject(new ApiError(404, "Not Found")));
    const store = renderDialog((s) => s.setState({ connectionMode: "live", getClient: () => client }));
    act(() => store.getState().openTeammateImport("opensecond:teammate/product-friend"));
    fireEvent.click(screen.getByTestId("import-teammate-submit"));
    await waitFor(() => expect(screen.getByTestId("import-teammate-problem")).toHaveAttribute("data-problem", "outdated"));
    expect(importTeammate).toHaveBeenCalledWith("product-friend");
    expect(screen.getByTestId("import-teammate-problem")).toHaveTextContent("Update OpenSecond on your server");
    expect(store.getState().teammateImport).not.toBeNull();
  });

  it("imports, closes, and opens the new teammate's chat", async () => {
    const { client, importTeammate } = fakeClient(() =>
      Promise.resolve({ teammate: { id: "product-friend", name: "Product Friend", room: 2 } }),
    );
    const store = renderDialog((s) => s.setState({ connectionMode: "live", getClient: () => client }));
    act(() => store.getState().openTeammateImport("opensecond:teammate/product-friend"));
    fireEvent.click(screen.getByTestId("import-teammate-submit"));
    await waitFor(() => expect(store.getState().teammateImport).toBeNull());
    expect(importTeammate).toHaveBeenCalledWith("product-friend");
    expect(await screen.findByText("Product Friend joined your team")).toBeInTheDocument();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 2 });
  });
});
