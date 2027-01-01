import { AboutYouScreen as ExtAboutYouScreen, type MemoryMobileHost } from "@opensecond/ext-memory/mobile";
import { useNavigation } from "@react-navigation/native";
import { useCallback, useMemo } from "react";
import { parseInstant, shortDate } from "@/format/time";
import { usePluginEnabled } from "@/plugins/contributions";
import { createMobileHostUi } from "@/plugins/hostUi";
import { useMemoryMobileUiKit } from "@/plugins/mobileHostUiKit";
import { useSession } from "@/state/hooks";
import { useFacts } from "@/state/queries";
import { EmptyState, Screen, usePullRefresh } from "@/ui";
import { useFactChange } from "./useFactChange";

function formatShortDate(isoInstant: string): string | null {
  const date = parseInstant(isoInstant);
  return date ? shortDate(date) : null;
}

/** Thin Mobile host-bound adapter rendering `@opensecond/ext-memory/mobile`'s `AboutYouScreen`. */
export function AboutYouScreen() {
  const memoryEnabled = usePluginEnabled("memory");
  const navigation = useNavigation();
  const hasServer = useSession((s) => s.serverUrl !== null);
  const facts = useFacts(memoryEnabled);
  const pull = usePullRefresh(facts.refetch);
  const change = useFactChange();
  const uiKit = useMemoryMobileUiKit();
  const hostUi = useMemo(() => createMobileHostUi(), []);

  const openFact = useCallback((id: string) => navigation.navigate("Fact", { id }), [navigation]);

  const host = useMemo<MemoryMobileHost>(
    () => ({
      hasServer,
      data: facts.data,
      isPending: facts.isPending,
      isError: facts.isError,
      error: facts.error,
      refreshing: pull.refreshing,
      onRefresh: pull.onRefresh,
      change,
      openFact,
      confirm: (request) => hostUi.confirm(request),
      formatShortDate,
    }),
    [hasServer, facts.data, facts.isPending, facts.isError, facts.error, pull.refreshing, pull.onRefresh, change, openFact, hostUi],
  );

  if (!memoryEnabled) {
    return (
      <Screen>
        <EmptyState
          icon="book-outline"
          title="Memory is turned off"
          message="Enable Memory in Settings → Extensions to view and manage what your assistant knows about you."
        />
      </Screen>
    );
  }

  return <ExtAboutYouScreen uiKit={uiKit} host={host} />;
}
