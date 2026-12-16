import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { TaskArtifact, TaskPage } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { PREVIEW_ISSUES } from "@/features/phase3Data.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SPLIT_MIN_WIDTH, TaskDetailPage } from "./TaskDetailPage.tsx";
import { MediaGallery } from "./MediaGallery.tsx";
import { isLogArtifact, isTraceMoment, mediaKind, splitOutputs } from "./threadState.ts";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const at = (min: number) => new Date(Date.UTC(2026, 10, 27, 4, min)).toISOString();

/** A task waiting on its owner, with a full set of outputs, a browser log and lifecycle lines, like a real launch task. */
function waitingTask(): TaskPage {
  const base = PREVIEW_ISSUES.find((i) => i.id === 204)!;
  return {
    ...base,
    id: 906,
    key: "E-906",
    title: "Launch social profile: pick handle and prepare assets",
    owner: "assistant",
    status: "waiting",
    section: "needs_you",
    project: "Launch",
    decideBy: "2026-12-15",
    action: "Pick the handle, then sign up",
    live: null,
    plan: null,
    fullPlan: null,
    ultraRun: null,
    findings: [],
    subtasks: [],
    sessions: [],
    runs: [],
    body: "Prepare the social profile end to end.",
    decision: {
      kind: "choose",
      asked: at(49),
      question: "Pick a handle from the shortlist and sign up, or park until naming is settled.",
      context: "All four shortlist handles are still free.",
      options: ["I signed up", "Park until naming is settled", "Later"],
      notes: ["I set up the profile, bio and avatar", "It stays parked until naming is settled", "It waits"],
      recommend: 1,
    },
    artifacts: [
      {
        id: 10854,
        kind: "html",
        name: "profile-preview.html",
        caption: "Handle comparison & 5 post drafts",
        url: "/api/artifacts/10854",
        at: at(49),
      },
      {
        id: 10846,
        kind: "image",
        name: "avatar-400.svg",
        caption: "Avatar mark",
        thumb: "/api/artifacts/10846/thumb",
        url: "/api/artifacts/10846",
        at: at(47),
      },
      { id: 10845, kind: "image", name: "header-1500x500.svg", caption: "Profile banner", url: "/api/artifacts/10845", at: at(47) },
      { id: 10811, kind: "md", name: "task-906.md", caption: "Browser log", url: "/api/artifacts/10811", at: at(41) },
    ],
    history: [
      { at: at(40), who: "assistant", text: "Created by the assistant" },
      { at: at(40), who: "assistant", text: "Requested by the owner: their message at 07:40 in Launch." },
      { at: at(41), who: "assistant", text: "A worker started on it" },
      { at: at(42), who: "worker", text: "All four shortlist handles are available in the live check." },
      {
        at: at(49),
        who: "worker",
        text: "I'd take the primary handle. The signup step is yours.\n\n- [confirm] Which email address should be used for signup?",
      },
      { at: at(55), who: "assistant", text: "Re-checked: still needs you" },
    ],
  };
}

function renderLive(task: TaskPage, ui?: ReactNode) {
  const htmlCalls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn((input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/tasks/906")) {
        return Promise.resolve(new Response(JSON.stringify(task), { status: 200, headers: { "content-type": "application/json" } }));
      }
      if (url.includes("/api/artifacts/10854")) {
        htmlCalls.push(url);
        return Promise.resolve(new Response("<html><head></head><body><h1>Handle report</h1></body></html>", { status: 200 }));
      }
      if (url.includes("/api/artifacts/"))
        return Promise.resolve(new Response("<svg xmlns='http://www.w3.org/2000/svg'/>", { status: 200 }));
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
    }),
  );
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({ connectionMode: "live", activeUrl: "http://100.64.0.5:8787" });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          {ui ?? <TaskDetailPage taskId={906} isMac={false} onOpenExternal={() => undefined} />}
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { store, htmlCalls };
}

describe("Task details, split workspace: outputs first", () => {
  it("tells lifecycle lines and run logs apart from real words and real outputs", () => {
    expect(isTraceMoment({ who: "assistant", text: "Requested by the owner: their message at 07:40" })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: "A worker started on it" })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: "Re-checked: still needs you" })).toBe(true);
    expect(isTraceMoment({ who: "worker", text: "All four handles are free." })).toBe(false);
    expect(isTraceMoment({ who: "owner", text: "A worker should do the banner too." })).toBe(false);
    expect(isLogArtifact({ name: "AB-12.md", caption: null })).toBe(true);
    expect(isLogArtifact({ name: "notes.md", caption: "Browser log" })).toBe(true);
    expect(isLogArtifact({ name: "shot.jpg", caption: "Opened https://example.com in your Personal Chrome" })).toBe(true);
    expect(isLogArtifact({ name: "beta-invite.md", caption: "The invite" })).toBe(false);
    const split = splitOutputs(waitingTask().artifacts);
    expect(split.preview?.name).toBe("profile-preview.html");
    expect(split.media.map((a) => a.id)).toEqual([10846, 10845]);
    expect(split.logs.map((a) => a.id)).toEqual([10811]);
    expect(split.files).toEqual([]);
  });

  it("shows the outputs while the task needs you, never behind an evidence fold", async () => {
    const { htmlCalls } = renderLive(waitingTask());
    expect(await screen.findByTestId("task-status-badge")).toHaveTextContent("Needs you");

    const summary = await screen.findByTestId("task-result");
    expect(summary).toHaveAttribute("data-state", "waiting");
    expect(summary).toHaveTextContent("recommends");
    expect(summary).toHaveTextContent("I'd take the primary handle");
    expect(within(summary).getByTestId("task-result-callout")).toHaveTextContent("Which email address");

    const preview = screen.getByTestId("task-result-file-10854");
    expect(preview).toHaveAttribute("data-preview", "html");
    expect(within(preview).getByRole("button", { name: "Open" })).toBeInTheDocument();
    expect(within(preview).getByRole("button", { name: "Expand" })).toBeInTheDocument();
    await waitFor(() => expect(htmlCalls.length).toBeGreaterThan(0));
    expect(await within(preview).findByTitle("profile-preview.html")).toBeInTheDocument();

    const gallery = screen.getByTestId("task-media-gallery");
    expect(gallery).toHaveTextContent("2 images · 1 log in Activity");
    expect(within(gallery).getByTestId("media-thumb-10846")).toBeInTheDocument();
    expect(within(gallery).getByTestId("media-thumb-10845")).toBeInTheDocument();
    expect(gallery).not.toHaveTextContent("task-906.md");
    expect(screen.queryByTestId("task-output-files")).not.toBeInTheDocument();
    expect(screen.queryByTestId("evidence-toggle-906")).not.toBeInTheDocument();
    expect(screen.queryByText(/Show evidence/)).not.toBeInTheDocument();
  });

  it("answers the decision in a flat card: no Decide button, no repeated title, key or project, the recommended option preselected, then Confirm", async () => {
    renderLive(waitingTask());
    const card = await screen.findByTestId("decision-card-906");
    expect(card).toHaveAttribute("data-flat", "true");
    expect(screen.queryByTestId("task-waiting-hero")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Decide$/ })).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-primary-action")).not.toBeInTheDocument();
    expect(card).not.toHaveTextContent("Launch social profile");
    expect(card).not.toHaveTextContent("E-906");
    expect(card).not.toHaveTextContent("Launch");
    expect(card).toHaveTextContent("Needs you");
    expect(card).toHaveTextContent("Pick a handle from the shortlist");

    const recommended = within(card).getByRole("button", { name: /^Park until naming is settled/ });
    expect(recommended).toHaveAttribute("aria-pressed", "true");
    expect(recommended).toHaveTextContent("Suggested");
    // Picking an option only selects it; the Confirm button sends it.
    fireEvent.click(within(card).getByRole("button", { name: /^I signed up/ }));
    expect(within(card).getByRole("button", { name: /^I signed up/ })).toHaveAttribute("aria-pressed", "true");
    expect(within(card).getByRole("button", { name: "Confirm · I signed up" })).toBeInTheDocument();
  });

  it("keeps the conversation to real words; lifecycle lines and the browser log live in Activity & logs", async () => {
    renderLive(waitingTask());
    const thread = await screen.findByTestId("task-unified-thread");
    expect(thread).toHaveTextContent("All four shortlist handles are available");
    expect(thread).not.toHaveTextContent("Requested by the owner");
    expect(thread).not.toHaveTextContent("A worker started on it");
    expect(thread).not.toHaveTextContent("Re-checked");
    expect(thread).not.toHaveTextContent("task-906.md");

    const activity = screen.getByTestId("task-trace");
    expect(activity).toHaveAttribute("data-open", "false");
    expect(activity).toHaveTextContent("Activity & logs");
    fireEvent.click(within(activity).getByRole("button", { name: /^Activity & logs/ }));
    expect(activity).toHaveTextContent("Requested by the owner");
    expect(activity).toHaveTextContent("A worker started on it");
    expect(within(activity).getByTestId("task-thread-artifact-10811")).toHaveTextContent("task-906.md");

    expect(screen.getByTestId("task-brief-fold")).toHaveAttribute("data-open", "false");
    expect(screen.getByTestId("task-details-fold")).toHaveAttribute("data-open", "false");
    expect(screen.getByLabelText("Message or steer task")).toHaveAttribute("placeholder", "Ask for a revision or follow up...");
  });

  it("puts the rail beside the outputs when wide, and stacks it under them when narrow", async () => {
    renderLive(waitingTask());
    const workspace = await screen.findByTestId("task-workspace");
    // jsdom measures 0 wide: one column, the rail between the outputs and the conversation.
    expect(workspace).toHaveAttribute("data-layout", "stacked");
    const canvas = screen.getByTestId("task-canvas");
    const order = Array.from(canvas.children).map((el) => el.getAttribute("data-testid"));
    expect(order.indexOf("task-result")).toBeLessThan(order.indexOf("task-rail"));
    expect(order.indexOf("task-rail")).toBeLessThan(order.indexOf("task-unified-thread"));
    expect(screen.queryByRole("complementary", { name: "Decision and details" })).not.toBeInTheDocument();
    cleanup();

    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ width: SPLIT_MIN_WIDTH + 340 } as DOMRect);
    renderLive(waitingTask());
    await screen.findByTestId("decision-card-906");
    expect(screen.getByTestId("task-workspace")).toHaveAttribute("data-layout", "split");
    const rail = screen.getByRole("complementary", { name: "Decision and details" });
    expect(within(rail).getByTestId("decision-card-906")).toBeInTheDocument();
    expect(within(rail).getByTestId("task-trace")).toBeInTheDocument();
    expect(within(screen.getByTestId("task-canvas")).queryByTestId("task-rail")).not.toBeInTheDocument();
    expect(within(screen.getByTestId("task-canvas")).getByTestId("task-result-file-10854")).toBeInTheDocument();
  });

  it("keeps one header row: key, state and facts, with the room as the way back", async () => {
    renderLive(waitingTask());
    const header = await screen.findByTestId("task-header");
    await waitFor(() => expect(within(header).getByTestId("task-status-badge")).toHaveTextContent("Needs you"));
    expect(within(header).getByTestId("task-breadcrumb")).toHaveTextContent("E-906");
    expect(within(header).getByTestId("task-meta")).toHaveTextContent(/Asked .* · Decide by/);
    expect(within(header).queryByText("Launch social profile: pick handle and prepare assets")).not.toBeInTheDocument();
    expect(screen.getByTestId("task-title")).toHaveTextContent("Launch social profile: pick handle and prepare assets");
  });
});

describe("Task details: the media gallery", () => {
  const media: TaskArtifact[] = [
    { id: 1, kind: "image", name: "avatar.png", caption: "Avatar", url: "/api/artifacts/1", at: at(1) },
    {
      id: 2,
      kind: "video/mp4",
      name: "walkthrough.mp4",
      caption: "Walkthrough",
      thumb: "/api/artifacts/2/thumb",
      url: "/api/artifacts/2",
      at: at(2),
    },
    { id: 3, kind: "file", name: "banner.webp", caption: null, url: "/api/artifacts/3", at: at(3) },
  ];

  function renderGallery(onOpen = vi.fn()) {
    URL.createObjectURL = vi.fn(() => "blob:media");
    URL.revokeObjectURL = vi.fn();
    renderLive(waitingTask(), <MediaGallery items={media} onOpen={onOpen} />);
    return onOpen;
  }

  it("finds pictures and videos by kind, MIME type or file name, and keeps them out of the file list", () => {
    expect(mediaKind({ kind: "video", name: "x" })).toBe("video");
    expect(mediaKind({ kind: "file", name: "demo.MOV" })).toBe("video");
    expect(mediaKind({ kind: "file", name: "clip.webm" })).toBe("video");
    expect(mediaKind({ kind: "image/gif", name: "a" })).toBe("image");
    expect(mediaKind({ kind: "file", name: "shot.jpeg" })).toBe("image");
    expect(mediaKind({ kind: "pdf", name: "brief.pdf" })).toBeNull();
    const split = splitOutputs([...media, { id: 4, kind: "pdf", name: "brief.pdf", url: "/a/4", at: at(4) }]);
    expect(split.media.map((a) => a.id)).toEqual([1, 2, 3]);
    expect(split.files.map((a) => a.id)).toEqual([4]);
  });

  it("features one item on the stage, plays a video inline, and switches from the filmstrip", async () => {
    const onOpen = renderGallery();
    const gallery = screen.getByTestId("task-media-gallery");
    expect(gallery).toHaveTextContent("2 images · 1 video");
    expect(screen.getByTestId("media-counter")).toHaveTextContent("1 / 3");
    expect(await within(screen.getByTestId("media-stage")).findByTestId("media-image")).toHaveAttribute("alt", "Avatar");
    expect(within(screen.getByTestId("media-thumb-2")).getByTestId("media-play-badge")).toBeInTheDocument();
    expect(within(screen.getByTestId("media-thumb-1")).queryByTestId("media-play-badge")).not.toBeInTheDocument();
    expect(screen.getByTestId("media-thumb-1")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByTestId("media-thumb-2"));
    expect(screen.getByTestId("media-counter")).toHaveTextContent("2 / 3");
    expect(screen.getByTestId("media-active-name")).toHaveTextContent("Walkthrough");
    const video = within(screen.getByTestId("media-stage")).getByTestId("media-video");
    expect(video).toHaveAttribute("controls");
    expect(video).toHaveAttribute("playsinline");
    expect(video).toHaveAttribute("preload", "metadata");
    expect(screen.getByTestId("media-thumb-2")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(within(gallery).getByRole("button", { name: "Open" }));
    expect(onOpen).toHaveBeenCalledWith(media[1]);
  });

  it("opens a fullscreen lightbox that steps with the arrow keys and closes with Esc", () => {
    renderGallery();
    fireEvent.click(within(screen.getByTestId("task-media-gallery")).getByRole("button", { name: "Expand" }));
    const box = screen.getByTestId("media-lightbox");
    expect(box).toHaveAttribute("aria-modal", "true");
    expect(box).toHaveClass("eh-no-drag");
    expect(box).toHaveTextContent("1 / 3");
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByTestId("media-lightbox")).toHaveTextContent("2 / 3");
    expect(within(screen.getByTestId("media-lightbox")).getByTestId("media-video")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    expect(screen.getByTestId("media-lightbox")).toHaveTextContent("3 / 3");
    fireEvent.click(within(screen.getByTestId("media-lightbox")).getByRole("button", { name: "Next" }));
    expect(screen.getByTestId("media-lightbox")).toHaveTextContent("1 / 3");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("media-lightbox")).not.toBeInTheDocument();
    // The stage follows where the lightbox was left.
    expect(screen.getByTestId("media-counter")).toHaveTextContent("1 / 3");
  });
});

describe("Task details: result rounds", () => {
  const shot = (id: number, name: string, round: number, position: number, minute: number): TaskArtifact => ({
    id,
    kind: "image",
    name,
    url: `/api/artifacts/${id}`,
    thumb: `/api/artifacts/${id}/thumb`,
    at: at(minute),
    round,
    position,
  });
  const twoRounds: TaskArtifact[] = [
    // As the server lists them: the latest round first, each in its own order.
    shot(21, "01-grouped-working-dark.png", 2, 0, 50),
    shot(22, "02-grouped-working-light.png", 2, 1, 50),
    shot(23, "03-expanded-steps-dark.png", 2, 2, 50),
    shot(24, "04-single-assistant-dark.png", 2, 3, 50),
    shot(25, "05-streaming-plus-working-dark.png", 2, 4, 50),
    shot(11, "01-multi-agent-thinking-dark.png", 1, 0, 10),
    shot(12, "02-multi-agent-thinking-light.png", 1, 1, 10),
    shot(13, "03-roster-active-dark.png", 1, 2, 10),
    shot(14, "04-single-assistant-dark.png", 1, 3, 10),
  ];

  function renderRounds(items: TaskArtifact[]) {
    URL.createObjectURL = vi.fn(() => "blob:media");
    URL.revokeObjectURL = vi.fn();
    renderLive(waitingTask(), <MediaGallery items={items} logCount={2} onOpen={vi.fn()} />);
    return screen.getByTestId("task-media-gallery");
  }

  it("keeps one round quiet: no switcher and no Compare", () => {
    const gallery = renderRounds(twoRounds.filter((a) => a.round === 1));
    expect(within(gallery).queryByTestId("media-round-switcher")).not.toBeInTheDocument();
    expect(within(gallery).queryByTestId("media-compare-toggle")).not.toBeInTheDocument();
    expect(screen.getByTestId("media-count")).toHaveTextContent("4 images · 2 logs in Activity");
    expect(screen.getByTestId("media-active-name")).toHaveTextContent("01 Multi agent thinking · Dark");
    expect(screen.getByTestId("media-active-file")).toHaveTextContent("01-multi-agent-thinking-dark.png");
  });

  it("shows the latest round by default, in 01 → N order, and switches to a superseded one and back", async () => {
    const gallery = renderRounds(twoRounds);
    expect(gallery).toHaveAttribute("data-round", "2");
    expect(screen.getByTestId("media-round-switcher")).toHaveTextContent("Round 2(Latest)");
    expect(screen.getByTestId("media-count")).toHaveTextContent("5 images · 2 logs in Activity");
    const strip = screen.getByTestId("media-filmstrip");
    expect(Array.from(strip.querySelectorAll("button")).map((b) => b.getAttribute("data-testid"))).toEqual([
      "media-thumb-21",
      "media-thumb-22",
      "media-thumb-23",
      "media-thumb-24",
      "media-thumb-25",
    ]);
    expect(screen.getByTestId("media-thumb-22")).toHaveTextContent("02Grouped working · Warm Light");
    expect(screen.queryByTestId("media-superseded")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("media-round-switcher"));
    const menu = await screen.findByRole("menu", { name: "Result rounds" });
    expect(menu).toHaveTextContent("Round 2 · 5 images · Latest");
    fireEvent.click(within(menu).getByRole("menuitem", { name: /Round 1 · 4 images · Superseded/ }));

    expect(gallery).toHaveAttribute("data-round", "1");
    expect(screen.getByTestId("media-round-switcher")).toHaveTextContent("Round 1(Superseded)");
    expect(screen.getByTestId("media-superseded")).toHaveTextContent("Viewing superseded Round 1");
    expect(screen.getByTestId("media-counter")).toHaveTextContent("1 / 4");
    fireEvent.click(screen.getByTestId("media-back-to-latest"));
    expect(gallery).toHaveAttribute("data-round", "2");
    expect(screen.queryByTestId("media-superseded")).not.toBeInTheDocument();
  });

  it("compares two rounds with a wipe, side by side, and a focus on the change", () => {
    renderRounds(twoRounds);
    fireEvent.click(screen.getByTestId("media-compare-toggle"));
    expect(screen.getByTestId("media-compare-toggle")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("media-count")).toHaveTextContent("Round 1 vs Round 2 · 4 pairs");
    expect(screen.getByTestId("media-compare-title")).toHaveTextContent("Round 1 → Round 2 · 01 Grouped working · Dark");
    expect(screen.getByTestId("media-wipe-before")).toHaveTextContent("Before · Round 1");
    expect(screen.getByTestId("media-wipe-after")).toHaveTextContent("After · Round 2");

    const handle = screen.getByTestId("media-wipe-handle");
    expect(handle).toHaveAttribute("role", "slider");
    expect(handle).toHaveAttribute("aria-valuenow", "50");
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(handle).toHaveAttribute("aria-valuenow", "54");
    fireEvent.keyDown(handle, { key: "Home" });
    expect(handle).toHaveAttribute("aria-valuenow", "0");

    // Four pairs by place; the fifth frame is new in Round 2.
    const pairs = screen.getByTestId("media-pairstrip");
    expect(within(pairs).getAllByRole("button")).toHaveLength(4);
    expect(within(pairs).getByTestId("media-new-25")).toHaveTextContent("05New in Round 2");
    fireEvent.click(screen.getByTestId("media-pair-2"));
    expect(screen.getByTestId("media-compare-title")).toHaveTextContent("03 Expanded steps · Dark");

    fireEvent.click(screen.getByTestId("media-focus-change"));
    expect(screen.getByTestId("media-focus-change")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("media-wipe")).toHaveAttribute("data-zoom", "true");

    fireEvent.click(screen.getByRole("radio", { name: "Side by side" }));
    const side = screen.getByTestId("media-side-by-side");
    expect(side).toHaveTextContent("Round 1");
    expect(side).toHaveTextContent("Round 2");
    expect(screen.queryByTestId("media-wipe")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("media-compare-toggle"));
    expect(screen.queryByTestId("media-compare")).not.toBeInTheDocument();
  });

  it("routes lines by their kind first, and older lines by what they say", () => {
    expect(isTraceMoment({ who: "assistant", text: "Ready for a first look", kind: "checkpoint" })).toBe(false);
    expect(isTraceMoment({ who: "owner", text: "Group them", kind: "message" })).toBe(false);
    expect(isTraceMoment({ who: "assistant", text: "Each agent has its own row", kind: "trace" })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: "Ship round 2?", kind: "ask" })).toBe(true);
    // Older lines, without a kind.
    expect(isTraceMoment({ who: "assistant", text: "Note on E-12: rows render per agent" })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: 'Runner session "r-9f02": finished' })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: "Plan set: 5 steps" })).toBe(true);
    expect(isTraceMoment({ who: "owner", text: "Renamed: Old → New" })).toBe(true);
    expect(isTraceMoment({ who: "worker", text: "Ran `pnpm test`: 711 passed" })).toBe(true);
    expect(isTraceMoment({ who: "worker", text: "Committed aa40e2ed per-agent rows" })).toBe(true);
    expect(isTraceMoment({ who: "worker", text: "Each active agent now has its own row. Ready for a first look." })).toBe(false);
    expect(isTraceMoment({ who: "owner", text: "Group the working circles together" })).toBe(false);
  });

  it("keeps the conversation to people and checkpoints, and a round pill opens its round in the gallery", async () => {
    URL.createObjectURL = vi.fn(() => "blob:media");
    URL.revokeObjectURL = vi.fn();
    const task: TaskPage = {
      ...waitingTask(),
      artifacts: twoRounds,
      history: [
        { at: at(5), who: "assistant", text: "Created by the assistant", kind: "trace" },
        { at: at(6), who: "assistant", text: "Plan set: 5 steps", kind: "trace" },
        { at: at(10), who: "worker", text: "Each active agent now has its own live row.", kind: "checkpoint", round: 1 },
        { at: at(11), who: "worker", text: "Note on the roster: popover marks the speaker", kind: "trace" },
        { at: at(30), who: "owner", text: "Group the working circles together.", kind: "message" },
        { at: at(50), who: "worker", text: "Grouped the agents into one pill.", kind: "checkpoint", round: 2 },
        { at: at(55), who: "assistant", text: "Ship round 2?", kind: "ask" },
      ],
    };
    renderLive(task);
    const thread = await screen.findByTestId("task-unified-thread");
    expect(within(thread).getByTestId("task-conversation-note")).toHaveTextContent("People and checkpoints only");
    expect(thread).toHaveTextContent("Each active agent now has its own live row.");
    expect(thread).toHaveTextContent("Group the working circles together.");
    expect(thread).not.toHaveTextContent("Plan set");
    expect(thread).not.toHaveTextContent("Note on the roster");
    expect(thread).not.toHaveTextContent("Ship round 2?");
    expect(screen.getByTestId("task-trace")).toHaveTextContent("Kept out of the conversation");

    const pill = within(thread).getByTestId("task-round-pill-1");
    expect(pill).toHaveTextContent("Round 1 · 4 images");
    expect(within(pill).getByTestId("round-tag-superseded")).toHaveTextContent("Superseded");
    const gallery = screen.getByTestId("task-media-gallery");
    expect(gallery).toHaveAttribute("data-round", "2");
    fireEvent.click(pill);
    expect(gallery).toHaveAttribute("data-round", "1");
    expect(screen.getByTestId("media-superseded")).toBeInTheDocument();
  });
});
