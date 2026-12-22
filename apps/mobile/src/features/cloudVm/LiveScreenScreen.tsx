import { useCallback, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import type { ScreenSessionSnapshot, SignedViewerTokenDto } from "@/api";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { api } from "@/services";
import { useTheme } from "@/theme";
import { Button, Card, Chip, Screen, Text } from "@/ui";
import { buildSelkiesOfferSignal, controlStateBadge } from "./cloudVmModel";

type ViewerStatus = "connecting" | "connected" | "disconnected" | "error";

export function LiveScreenScreen({ route, navigation }: RootScreenProps<"LiveScreen">) {
  const { vmId, hostname } = route.params;
  const { colors, radius, spacing } = useTheme();
  const [status, setStatus] = useState<ViewerStatus>("connecting");
  const [session, setSession] = useState<ScreenSessionSnapshot | null>(null);
  const [tokenRedeemed, setTokenRedeemed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const sessionIdRef = useRef<string | null>(null);
  const viewerIdRef = useRef<string | null>(null);
  const tokenRef = useRef<SignedViewerTokenDto | null>(null);

  const closeActive = useCallback(async () => {
    const sid = sessionIdRef.current;
    sessionIdRef.current = null;
    viewerIdRef.current = null;
    tokenRef.current = null;
    if (sid) {
      await api.liveScreen.close(sid).catch(() => undefined);
    }
  }, []);

  useEffect(() => {
    let canceled = false;

    const connect = async () => {
      try {
        const created = await api.liveScreen.create({ vmId, mode: "interactive", enableWebrtc: true });
        if (canceled) {
          await api.liveScreen.close(created.session.id).catch(() => undefined);
          return;
        }
        const viewerId = created.viewerToken.claims.viewerId;
        sessionIdRef.current = created.session.id;
        viewerIdRef.current = viewerId;
        tokenRef.current = created.viewerToken;
        setSession(created.session);

        const sig = await api.liveScreen.signal(created.session.id, buildSelkiesOfferSignal(viewerId, created.viewerToken, 1));
        if (canceled) return;
        tokenRef.current = null;
        setTokenRedeemed(sig.tokenRedeemed);
        setSession(sig.session);
        setStatus("connected");
      } catch (err) {
        if (canceled) return;
        setError(err instanceof Error ? err.message : "Unable to connect to Live Screen");
        setStatus("error");
      }
    };

    inBackground(connect(), "LiveScreenScreen: connect");
    return () => {
      canceled = true;
      inBackground(closeActive(), "LiveScreenScreen: cleanup");
    };
  }, [closeActive, vmId]);

  const handleTakeOver = () => {
    const sid = sessionIdRef.current;
    const vid = viewerIdRef.current;
    if (!sid || !vid) return;
    setBusy(true);
    setError(null);
    const run = async () => {
      try {
        const res = await api.liveScreen.takeover(sid, {
          viewerId: vid,
          ...(tokenRef.current ? { viewerToken: tokenRef.current } : {}),
        });
        tokenRef.current = null;
        setSession(res.session);
      } catch (err) {
        setError(err instanceof Error ? err.message : "Could not take over control");
      } finally {
        setBusy(false);
      }
    };
    inBackground(run(), "LiveScreenScreen: takeover");
  };

  const handleHandBack = () => {
    const sid = sessionIdRef.current;
    const vid = viewerIdRef.current;
    if (!sid || !vid) return;
    setBusy(true);
    setError(null);
    const run = async () => {
      try {
        const res = await api.liveScreen.handback(sid, { viewerId: vid });
        setSession(res.session);
      } catch (err) {
        setError(err instanceof Error ? err.message : "Could not hand back control");
      } finally {
        setBusy(false);
      }
    };
    inBackground(run(), "LiveScreenScreen: handback");
  };

  const handleDisconnect = () => {
    const run = async () => {
      await closeActive();
      setStatus("disconnected");
      navigation.goBack();
    };
    inBackground(run(), "LiveScreenScreen: disconnect");
  };

  const control = controlStateBadge(session?.controlState ?? "observing");
  const ownerInControl = session?.controlState === "owner_in_control";

  return (
    <Screen scroll>
      <Card>
        <Text variant="headline">{hostname ?? vmId}</Text>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
          <Chip label={control.label} tone={control.tone} />
          <Chip label="Zero open ports" tone="muted" icon="shield-checkmark-outline" />
          {tokenRedeemed ? <Chip label="Single-use token" tone="done" /> : null}
        </View>
        <View
          style={{
            minHeight: 220,
            borderRadius: radius.lg,
            borderWidth: 1,
            borderColor: colors.border,
            backgroundColor: colors.background,
            alignItems: "center",
            justifyContent: "center",
            padding: spacing.lg,
            gap: spacing.xs,
          }}
        >
          <Text variant="callout" tone="secondary">
            {status === "connecting"
              ? "Establishing Selkies signaling handshake…"
              : status === "connected"
                ? `Connected · ${session?.displayBind ?? "127.0.0.1:8080"}`
                : status === "error"
                  ? "Live Screen unavailable"
                  : "Disconnected"}
          </Text>
          {error ? (
            <Text variant="footnote" tone="danger">
              {error}
            </Text>
          ) : null}
        </View>
        <View style={{ gap: spacing.sm }}>
          {!ownerInControl ? (
            <Button label="Take over" icon="hand-left-outline" disabled={busy || status !== "connected"} onPress={handleTakeOver} block />
          ) : (
            <Button
              label="Hand back"
              icon="arrow-undo-outline"
              variant="secondary"
              disabled={busy || status !== "connected"}
              onPress={handleHandBack}
              block
            />
          )}
          <Button label="Disconnect" icon="close-circle-outline" variant="plain" onPress={handleDisconnect} block />
        </View>
      </Card>
    </Screen>
  );
}
