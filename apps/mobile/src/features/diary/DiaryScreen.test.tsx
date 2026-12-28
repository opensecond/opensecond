import type { DiaryBook as Book } from "@opensecond/ext-diary/model";
import {
  DiaryScreen,
  diaryListItemKey,
  flattenDiaryGroups,
  getDiaryListItemType,
  type DiaryMobileUiKit,
} from "@opensecond/ext-diary/mobile";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ASSISTANT, OWNER, type Note } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string } & Record<string, unknown>;

const mockState = vi.hoisted(() => ({
  flashProps: null as Record<string, unknown> | null,
  book: { notes: [], outbox: {}, draft: "", refused: {} } as Book,
}));

const testUiKit: DiaryMobileUiKit = {
  theme: {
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
  },
  hairlineWidth: 1,
  isNativeBarItems: true,
  emberTint: "#FFB84D",
  View: ({ children }: Props) => <div>{children}</div>,
  Pressable: ({ children }: Props) => <button type="button">{children}</button>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextInput: () => <input />,
  ScrollView: ({ children }: Props) => <div>{children}</div>,
  KeyboardAvoider: ({ children }: Props) => <div>{children}</div>,
  RefreshControl: () => null,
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
  SectionHeading: ({ children }: Props) => <h3>{children}</h3>,
  ActionSheet: () => null,
  FlashList: (props) => {
    mockState.flashProps = props as unknown as Record<string, unknown>;
    return (
      <div data-testid="diary-flash-list">
        {props.ListHeaderComponent}
        {props.data.length === 0 ? props.ListEmptyComponent : null}
        {props.data.map((item, index) => (
          <div key={props.keyExtractor(item, index)} data-item-type={props.getItemType ? props.getItemType(item, index) : undefined}>
            {props.renderItem({ item, index })}
          </div>
        ))}
      </div>
    );
  },
};

const testHostNavigation = { openRoute: vi.fn(), openSettings: vi.fn(), goBack: vi.fn() };
const testHostUi = {
  confirm: vi.fn(async () => false),
  notify: vi.fn(),
  copyText: vi.fn(async () => true),
  openExternal: vi.fn(async () => true),
};

function renderDiary(): string {
  return renderToStaticMarkup(
    <DiaryScreen
      uiKit={testUiKit}
      book={mockState.book}
      problem={null}
      older={false}
      loading={false}
      emberName="Nova"
      navigation={testHostNavigation}
      ui={testHostUi}
      onRefresh={vi.fn()}
      onRemoveNote={vi.fn()}
      onDismissProblem={vi.fn()}
    />,
  );
}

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
    const html = renderDiary();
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
    const html = renderDiary();
    expect(html).toContain('data-item-type="header"');
    expect(html).toContain('data-item-type="note"');
    expect(html).toContain('data-item-type="entry"');
    expect(html).toContain("Shipped the list migration");
    expect(mockState.flashProps?.extraData).toBeDefined();
  });
});
