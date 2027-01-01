// License: PolyForm-Noncommercial-1.0.0

import { useCallback, useMemo } from "react";
import { useTheme } from "@/design-system/index.ts";
import { OnboardingFlow, type OnboardingDemoStage } from "@/features/onboarding/OnboardingFlow.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { PluginRouteComponentProps } from "@/plugins/PluginRouteView.tsx";
import type { SessionTokens } from "@/shared/ipc.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const VALID_DEMO_STAGES: readonly OnboardingDemoStage[] = ["welcome", "home", "think", "teammates", "apps"];

function parseInitialStage(raw: string | undefined): OnboardingDemoStage | undefined {
  return VALID_DEMO_STAGES.find((stage) => stage === raw);
}

/** Desktop host adapter wiring `OnboardingFlow` onto the `"onboarding.page"` extension route. */
export function DesktopOnboardingPage({ params }: PluginRouteComponentProps) {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { applyServerThemePage } = useTheme();
  const store = useWorkspaceStoreApi();

  const handleStartHut = useCallback(async () => {
    const next = await bridge.hut.start();
    store.getState().setHutStatus(next);
    return next;
  }, [bridge, store]);

  const handleMintLocalPairCode = useCallback(async () => (await bridge.hut.pairCode()).code, [bridge]);
  const handleSaveSession = useCallback((tokens: SessionTokens) => bridge.credentials.setSession(tokens), [bridge]);

  const initialStage = parseInitialStage(params?.stage);
  const windowChrome = params?.windowChrome === "1";

  return (
    <OnboardingFlow
      onStartHut={handleStartHut}
      onMintLocalPairCode={handleMintLocalPairCode}
      onSaveSession={handleSaveSession}
      onSyncServerTheme={applyServerThemePage}
      windowChrome={windowChrome}
      {...(initialStage ? { initialStage } : {})}
    />
  );
}

export default DesktopOnboardingPage;
