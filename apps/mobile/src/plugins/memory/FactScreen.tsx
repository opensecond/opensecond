import { FactScreen as ExtFactScreen, type MemoryMobileHost } from "@opensecond/ext-memory/mobile";
import { useCallback, useMemo } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { usePluginEnabled } from "@/plugins/contributions";
import { createMobileHostUi } from "@/plugins/hostUi";
import { useMemoryMobileUiKit } from "@/plugins/mobileHostUiKit";
import { useFacts } from "@/state/queries";
import { EmptyState, Screen } from "@/ui";
import { useFactChange } from "./useFactChange";

/** Thin Mobile host-bound adapter rendering `@opensecond/ext-memory/mobile`'s `FactScreen`. */
export function FactScreen({ route, navigation }: RootScreenProps<"Fact">) {
  const memoryEnabled = usePluginEnabled("memory");
  const facts = useFacts(memoryEnabled);
  // Held separately from inline switches so a forget hides the fact at once while keeping its error visible.
  const change = useFactChange();
  const inlineChange = useFactChange();
  const uiKit = useMemoryMobileUiKit();
  const hostUi = useMemo(() => createMobileHostUi(), []);

  const goBack = useCallback(() => navigation.goBack(), [navigation]);
  const setTitle = useCallback((title: string) => navigation.setOptions({ title }), [navigation]);

  const host = useMemo<MemoryMobileHost>(
    () => ({
      data: facts.data,
      isPending: facts.isPending,
      isError: facts.isError,
      error: facts.error,
      change,
      inlineChange,
      goBack,
      setTitle,
      confirm: (request) => hostUi.confirm(request),
    }),
    [facts.data, facts.isPending, facts.isError, facts.error, change, inlineChange, goBack, setTitle, hostUi],
  );

  if (!memoryEnabled) {
    return (
      <Screen>
        <EmptyState
          icon="book-outline"
          title="Memory is turned off"
          message="Enable Memory in Settings → Extensions to edit facts your assistant remembers."
        />
      </Screen>
    );
  }

  return <ExtFactScreen factId={route.params.id} uiKit={uiKit} host={host} />;
}
