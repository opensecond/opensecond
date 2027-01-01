import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID, createDiaryExtension } from "@opensecond/ext-diary";
import type { DiaryScreenHeaderOptions, QuickNoteHeaderOptions } from "@opensecond/ext-diary/mobile";
import { createElement, lazy, useCallback, useMemo } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyDiaryScreen = lazy(async () => {
  const [
    { DiaryScreen },
    { ConnectionPill },
    { isOlderServer },
    { emberName },
    { useEmberTint },
    { inBackground },
    { headerItems },
    { diaryStore },
    { useDiary },
    { useNotes, useOpenSecondState },
    { useTheme },
    { usePullRefresh },
    { createMobileHostUi },
    { toMobileHostNavigation, useDiaryMobileUiKit },
  ] = await Promise.all([
    import("@opensecond/ext-diary/mobile"),
    import("@/features/connection/ConnectionPill"),
    import("@opensecond/ext-diary/store"),
    import("@/features/ember/name"),
    import("@/features/ember/useEmberTint"),
    import("@/log"),
    import("@/navigation/headerButtons"),
    import("@/services"),
    import("@/state/hooks"),
    import("@/state/queries"),
    import("@/theme"),
    import("@/ui"),
    import("../hostUi"),
    import("../mobileHostUiKit"),
  ]);
  function DiaryRouteAdapter({ navigation }: { readonly navigation: RootScreenProps<"Diary">["navigation"] }) {
    const { colors } = useTheme();
    const emberTint = useEmberTint();
    const uiKit = useDiaryMobileUiKit({ emberTint });
    const hostUi = useMemo(() => createMobileHostUi(), []);
    const hostNavigation = useMemo(() => toMobileHostNavigation(navigation), [navigation]);
    const notes = useNotes();
    const { refetch: refetchNotes } = notes;
    const pull = usePullRefresh(refetchNotes);
    const book = useDiary((s) => s.book);
    const problem = useDiary((s) => s.problem);
    const older = useDiary((s) => s.older) || isOlderServer(notes.error);
    const assistantName = emberName(useOpenSecondState().data);

    const onRemoveNote = useCallback((uid: string) => {
      diaryStore.getState().remove(uid);
    }, []);
    const onDismissProblem = useCallback(() => {
      diaryStore.getState().dismissProblem();
    }, []);
    const onSetHeaderOptions = useCallback(
      (options: DiaryScreenHeaderOptions) => {
        if (options.actionId && options.actionSymbol && options.actionLabel && options.onAction) {
          navigation.setOptions({
            unstable_headerRightItems: () =>
              headerItems(
                [
                  {
                    id: options.actionId!,
                    symbol: options.actionSymbol as Parameters<typeof headerItems>[0][number]["symbol"],
                    label: options.actionLabel!,
                    onPress: options.onAction!,
                  },
                ],
                colors.text,
              ),
          });
          return;
        }
        if (options.headerRight) {
          navigation.setOptions({ headerRight: options.headerRight });
        }
      },
      [navigation, colors.text],
    );
    const connectionBanner = useMemo(
      () => createElement(ConnectionPill, { onRetry: () => inBackground(refetchNotes(), "DiaryScreen: refetch") }),
      [refetchNotes],
    );

    return createElement(DiaryScreen, {
      uiKit,
      book,
      problem,
      older,
      loading: notes.isLoading,
      refreshing: pull.refreshing,
      emberName: assistantName,
      navigation: hostNavigation,
      ui: hostUi,
      onRefresh: pull.onRefresh,
      onRemoveNote,
      onDismissProblem,
      onSetHeaderOptions,
      connectionBanner,
    });
  }
  return { default: DiaryRouteAdapter };
});

const LazyQuickNoteScreen = lazy(async () => {
  const [
    { QuickNoteScreen },
    { Pressable },
    { useEmberTint },
    { inBackground },
    { diaryStore },
    { useDiary },
    { useNotes },
    { useTheme },
    { Icon },
    { createMobileHostUi },
    { toMobileHostNavigation, useDiaryMobileUiKit },
  ] = await Promise.all([
    import("@opensecond/ext-diary/mobile"),
    import("react-native"),
    import("@/features/ember/useEmberTint"),
    import("@/log"),
    import("@/services"),
    import("@/state/hooks"),
    import("@/state/queries"),
    import("@/theme"),
    import("@/ui"),
    import("../hostUi"),
    import("../mobileHostUiKit"),
  ]);
  function QuickNoteRouteAdapter({
    navigation,
    route,
  }: {
    readonly navigation: RootScreenProps<"QuickNote">["navigation"];
    readonly route: RootScreenProps<"QuickNote">["route"];
  }) {
    const { colors } = useTheme();
    const emberTint = useEmberTint();
    const uiKit = useDiaryMobileUiKit({ emberTint });
    const hostUi = useMemo(() => createMobileHostUi(), []);
    const hostNavigation = useMemo(() => toMobileHostNavigation(navigation), [navigation]);
    const notes = useNotes();
    const { refetch: refetchNotes } = notes;
    const book = useDiary((s) => s.book);
    const uid = route.params?.uid ?? null;

    const onSaveNote = useCallback((text: string, targetUid: string | null) => {
      diaryStore.getState().save(text, targetUid);
    }, []);
    const onRemoveNote = useCallback((targetUid: string) => {
      diaryStore.getState().remove(targetUid);
    }, []);
    const onKeepDraft = useCallback((draft: string) => {
      diaryStore.getState().keepDraft(draft);
    }, []);
    const onRefreshNotes = useCallback(() => {
      inBackground(refetchNotes(), "QuickNoteScreen: refetch");
    }, [refetchNotes]);
    const onSetHeaderOptions = useCallback(
      (options: QuickNoteHeaderOptions) => {
        navigation.setOptions({
          title: options.title,
          headerLeft:
            options.headerLeft ??
            (() =>
              createElement(
                Pressable,
                { onPress: options.onLeftPress, accessibilityRole: "button", accessibilityLabel: options.leftLabel, hitSlop: 12 },
                createElement(Icon, { name: "chevron-back", size: 22, color: colors.accent }),
              )),
          headerRight: options.headerRight,
        });
      },
      [navigation, colors.accent],
    );

    return createElement(QuickNoteScreen, {
      uiKit,
      uid,
      book,
      navigation: hostNavigation,
      ui: hostUi,
      onSaveNote,
      onRemoveNote,
      onKeepDraft,
      onRefreshNotes,
      onSetHeaderOptions,
    });
  }
  return { default: QuickNoteRouteAdapter };
});

function isDiaryScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Diary">["navigation"]; route: RootScreenProps<"Diary">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context && context.navigation && context.route);
}

const DiaryNotesSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isDiaryScreenProps(context)) return null;
  return createElement(LazyDiaryScreen, { navigation: context.navigation });
};

const DiaryRouteView: MobilePluginRouteComponent = ({ navigation, route }) => {
  if (!navigation || !route) return null;
  return createElement(LazyDiaryScreen, {
    navigation: navigation as RootScreenProps<"Diary">["navigation"],
  });
};

const QuickNoteRouteView: MobilePluginRouteComponent = ({ navigation, route, params }) => {
  if (!navigation || !route || typeof route !== "object") return null;
  const resolvedRoute = params === undefined || ("params" in route && route.params === params) ? route : { ...route, params };
  return createElement(LazyQuickNoteScreen, {
    navigation: navigation as RootScreenProps<"QuickNote">["navigation"],
    route: resolvedRoute as RootScreenProps<"QuickNote">["route"],
  });
};

export const diaryPlugin: ClientPlugin = createDiaryExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Personal notes, quick capture, and offline diary outbox.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "sidebar_section",
        slotId: "diary-notes",
        title: "Diary",
        route: DIARY_ROUTE_ID,
        priority: 70,
      },
    ],
    routes: [
      {
        routeId: DIARY_ROUTE_ID,
        title: "Diary",
        presentation: "screen",
      },
      {
        routeId: QUICK_NOTE_ROUTE_ID,
        title: "Quick note",
        presentation: "modal",
      },
    ],
  },
  slots: [
    {
      slotId: "diary-notes",
      loader: async () => ({ default: DiaryNotesSlot }),
    },
  ],
  routeLoaders: {
    [DIARY_ROUTE_ID]: async () => ({ default: DiaryRouteView }),
    [QUICK_NOTE_ROUTE_ID]: async () => ({ default: QuickNoteRouteView }),
  },
  onForeground(ctx) {
    ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
  },
  onNetworkChange(ctx) {
    ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const diaryManifest: ClientPluginManifest = diaryPlugin.manifest;
