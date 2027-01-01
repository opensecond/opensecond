import { useEffect, useState } from "react";
import { inBackground } from "@/log";
import { api, prefsStore } from "@/services";
import { useOpenSecondState } from "@/state/queries";
import { ErrorState, Loading } from "@/ui";
import { resolveSessionThread } from "./openTask";
import type { RootScreenProps } from "./types";

/** Redirects legacy `Session` deep links straight into the unified Thread `Chat` screen. */
export function SessionRedirectScreen({ route, navigation }: RootScreenProps<"Session">) {
  const { id } = route.params;
  const state = useOpenSecondState();
  const cachedRoom = resolveSessionThread(state.data, id).threadRoom;
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (cachedRoom != null) {
      prefsStore.getState().setRoom(cachedRoom);
      navigation.replace("Chat", { room: cachedRoom });
      return;
    }
    let cancelled = false;
    const resolve = async () => {
      try {
        const detail = await api.threads.get(`session:${id}`);
        if (cancelled) return;
        const room = detail.id;
        prefsStore.getState().setRoom(room);
        navigation.replace("Chat", { room });
      } catch (err) {
        if (cancelled) return;
        setError(err instanceof Error ? err.message : "Could not open session thread.");
      }
    };
    inBackground(resolve(), "SessionRedirectScreen: resolve");
    return () => {
      cancelled = true;
    };
  }, [attempt, cachedRoom, id, navigation]);

  if (error) {
    return (
      <ErrorState
        message={error}
        onRetry={() => {
          setError(null);
          setAttempt((n) => n + 1);
        }}
      />
    );
  }
  return <Loading label="Opening thread…" />;
}
