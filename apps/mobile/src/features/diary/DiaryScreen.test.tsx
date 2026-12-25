import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ASSISTANT, OWNER, type Note } from "@/api";
import type { Book } from "./book";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string } & Record<string, unknown>;

const mockState = vi.hoisted(() => ({
  flashProps: null as Record<string, unknown> | null,
  book: { notes: [], outbox: {}, draft: "", refused: {} } as Book,
}));

vi.mock("@shopify/flash-list", () => ({
  FlashList: <T,>(
    props: Props & {
      data: readonly T[];
      renderItem: (info: { item: T; index: number }) => ReactNode;
      keyExtractor?: (item: T, index: number) => string;
      getItemType?: (item: T, index: number) => string;
      ListHeaderComponent?: ReactNode;
      ListEmptyComponent?: ReactNode;
    },
  ) => {
    mockState.flashProps = props as Record<string, unknown>;
    return (
      <div data-testid="diary-flash-list">
        {props.ListHeaderComponent}
        {props.data.length === 0 ? props.ListEmptyComponent : null}
        {props.data.map((item, index) => (
          <div
            key={props.keyExtractor ? props.keyExtractor(item, index) : index}
            data-item-type={props.getItemType ? props.getItemType(item, index) : undefined}
          >
            {props.renderItem({ item, index })}
          </div>
        ))}
      </div>
    );
  },
}));

vi.mock("react-native", () => ({
  Alert: { alert: vi.fn() },
  Platform: { OS: "ios", Version: "26.0" },
  Pressable: ({ children }: Props) => <button type="button">{children}</button>,
  RefreshControl: () => null,
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 1 },
  View: ({ children }: Props) => <div>{children}</div>,
}));
vi.mock("@/features/connection/ConnectionPill", () => ({ ConnectionPill: () => null }));
vi.mock("@/features/ember/name", () => ({ emberName: () => "Nova" }));
vi.mock("@/features/ember/useEmberTint", () => ({ useEmberTint: () => "#FFB84D" }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/headerButtons", () => ({ headerItems: () => [] }));
vi.mock("@/services", () => ({ diaryStore: { getState: () => ({ remove: vi.fn(), dismissProblem: vi.fn() }) } }));
vi.mock("@/state/hooks", () => ({
  useDiary: (pick: (s: { book: typeof mockState.book; problem: null; older: boolean }) => unknown) =>
    pick({ book: mockState.book, problem: null, older: false }),
}));
vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: undefined }),
  useNotes: () => ({ isLoading: false, error: null, refetch: vi.fn(async () => undefined) }),
}));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      accent: "#FFB84D",
      accentSoft: "#FFF4E0",
      border: "#DDDDDD",
      danger: "#CC3333",
      surface: "#FFFFFF",
      surfaceRaised: "#F5F5F5",
      text: "#111111",
      textSecondary: "#555555",
      textTertiary: "#777777",
    },
    radius: { md: 10, lg: 14 },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xxl: 32 },
  }),
}));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button type="button">{label}</button>,
  EmptyState: ({ title, message }: { title: string; message: string }) => (
    <section>
      <h2>{title}</h2>
      <p>{message}</p>
    </section>
  ),
  Face: () => <span data-face="true" />,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: ({ label }: { label: string }) => <div>{label}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));
vi.mock("@/ui/markdownParse", () => ({ isRightToLeft: () => false }));

const { DiaryScreen, diaryListItemKey, flattenDiaryGroups, getDiaryListItemType } = await import("./DiaryScreen");

function note(uid: string, text: string, extra: Partial<Note> = {}): Note {
  return {
    uid,
    day: "2026-12-25",
    at: "2026-12-25T10:00:00Z",
    text,
    who: OWNER,
    ...extra,
  } as Note;
}

describe("DiaryScreen FlashList migration", () => {
  beforeEach(() => {
    mockState.flashProps = null;
    mockState.book = { notes: [], outbox: {}, draft: "", refused: {} };
  });

  it("flattens day groups preserving first/last rounded card flags and assistant entries", () => {
    expect(flattenDiaryGroups([])).toEqual([]);
    const n1 = note("u1", "First thought");
    const n2 = note("u2", "Second thought");
    const entry = note("a1", "Daily summary", { who: ASSISTANT });
    const flat = flattenDiaryGroups([{ key: "2026-12-25", title: "Today", data: [n1, n2, entry] }]);

    expect(flat.map((item) => diaryListItemKey(item))).toEqual(["header:2026-12-25", "u1", "u2", "a1"]);
    expect(flat.map((item) => getDiaryListItemType(item))).toEqual(["header", "note", "note", "entry"]);
    expect(flat[1]).toMatchObject({ kind: "note", first: true, last: false });
    expect(flat[2]).toMatchObject({ kind: "note", first: false, last: true });
    expect(flat[3]).toMatchObject({ kind: "entry", first: false });

    const onlyEntry = flattenDiaryGroups([{ key: "2026-12-24", title: "Yesterday", data: [entry] }]);
    expect(onlyEntry[1]).toMatchObject({ kind: "entry", first: true });
  });

  it("renders empty state when there are no diary notes", () => {
    const html = renderToStaticMarkup(<DiaryScreen navigation={{ navigate: vi.fn(), setOptions: vi.fn() } as never} route={{} as never} />);
    expect(html).toContain('data-testid="diary-flash-list"');
    expect(html).toContain("No notes yet");
    expect(mockState.flashProps?.contentContainerStyle).toMatchObject({ flexGrow: 1 });
    expect(mockState.flashProps?.getItemType).toBe(getDiaryListItemType);
  });

  it("renders day header, user notes, and assistant entry through FlashList", () => {
    mockState.book = {
      notes: [note("u1", "Shipped the list migration"), note("a1", "Calm progress today", { who: ASSISTANT })],
      outbox: {},
      draft: "",
      refused: {},
    };
    const html = renderToStaticMarkup(<DiaryScreen navigation={{ navigate: vi.fn(), setOptions: vi.fn() } as never} route={{} as never} />);
    expect(html).toContain('data-item-type="header"');
    expect(html).toContain('data-item-type="note"');
    expect(html).toContain('data-item-type="entry"');
    expect(html).toContain("Shipped the list migration");
    expect(mockState.flashProps?.extraData).toBeDefined();
  });
});
