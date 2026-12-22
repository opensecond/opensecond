import { useCallback, useEffect, useRef, useState } from "react";
import type { ScreenControlState, ScreenSessionSnapshot, SignedViewerTokenDto } from "@/api/types.ts";
import type { OpenSecondApiClient } from "@/api/client.ts";

export type LiveScreenStatus = "idle" | "connecting" | "connected" | "disconnected" | "error";

export interface LiveScreenSessionState {
  status: LiveScreenStatus;
  session: ScreenSessionSnapshot | null;
  controlState: ScreenControlState;
  transport: string;
  tokenRedeemed: boolean;
  answerReceived: boolean;
  remoteStream: MediaStream | null;
  error: string | null;
  busy: boolean;
  takeOver: () => Promise<void>;
  handBack: () => Promise<void>;
  disconnect: () => Promise<void>;
}

const FALLBACK_OFFER_SDP = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=opensecond-viewer\r\nt=0 0\r\n";

export function useLiveScreenSession(client: OpenSecondApiClient | null, vmId: string | null, active: boolean): LiveScreenSessionState {
  const [status, setStatus] = useState<LiveScreenStatus>("idle");
  const [session, setSession] = useState<ScreenSessionSnapshot | null>(null);
  const [transport, setTransport] = useState("webrtc_selkies");
  const [tokenRedeemed, setTokenRedeemed] = useState(false);
  const [answerReceived, setAnswerReceived] = useState(false);
  const [remoteStream, setRemoteStream] = useState<MediaStream | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const sessionIdRef = useRef<string | null>(null);
  const viewerIdRef = useRef<string | null>(null);
  const tokenRef = useRef<SignedViewerTokenDto | null>(null);
  const seqRef = useRef(0);
  const peerRef = useRef<RTCPeerConnection | null>(null);

  const cleanupPeer = useCallback(() => {
    if (peerRef.current) {
      peerRef.current.close();
      peerRef.current = null;
    }
    setRemoteStream(null);
  }, []);

  const closeActive = useCallback(async () => {
    const sid = sessionIdRef.current;
    sessionIdRef.current = null;
    viewerIdRef.current = null;
    tokenRef.current = null;
    seqRef.current = 0;
    cleanupPeer();
    if (client && sid) {
      try {
        await client.closeScreenSession(sid);
      } catch {
        // Ignore close errors during teardown.
      }
    }
  }, [cleanupPeer, client]);

  useEffect(() => {
    if (!active || !vmId || !client) {
      setStatus("idle");
      setSession(null);
      setTokenRedeemed(false);
      setAnswerReceived(false);
      setError(null);
      return undefined;
    }

    let canceled = false;
    setStatus("connecting");
    setError(null);
    setTokenRedeemed(false);
    setAnswerReceived(false);

    const start = async () => {
      try {
        const created = await client.createScreenSession({
          vmId,
          mode: "interactive",
          enableWebrtc: true,
        });
        if (canceled) {
          await client.closeScreenSession(created.session.id).catch(() => undefined);
          return;
        }
        const viewerId = created.viewerToken.claims.viewerId;
        sessionIdRef.current = created.session.id;
        viewerIdRef.current = viewerId;
        tokenRef.current = created.viewerToken;
        seqRef.current = 1;
        setSession(created.session);
        setTransport(created.transport);

        let offerSdp = FALLBACK_OFFER_SDP;
        if (typeof RTCPeerConnection === "function") {
          const pc = new RTCPeerConnection();
          peerRef.current = pc;
          pc.ontrack = (event) => {
            if (!canceled && event.streams[0]) {
              setRemoteStream(event.streams[0]);
            }
          };
          pc.onicecandidate = (event) => {
            const sid = sessionIdRef.current;
            const vid = viewerIdRef.current;
            if (!event.candidate?.candidate || !sid || !vid) return;
            seqRef.current += 1;
            client
              .sendScreenSignal(sid, {
                viewerId: vid,
                seq: seqRef.current,
                message: {
                  type: "ice_candidate",
                  candidate: event.candidate.candidate,
                  sdpMid: event.candidate.sdpMid ?? undefined,
                  sdpMlineIndex: event.candidate.sdpMLineIndex ?? undefined,
                },
              })
              .catch(() => undefined);
          };
          const offer = await pc.createOffer({ offerToReceiveVideo: true });
          await pc.setLocalDescription(offer);
          if (offer.sdp?.startsWith("v=0")) {
            offerSdp = offer.sdp;
          }
        }

        const sig = await client.sendScreenSignal(created.session.id, {
          viewerId,
          viewerToken: created.viewerToken,
          seq: 1,
          message: { type: "offer", sdp: offerSdp },
        });
        if (canceled) return;
        tokenRef.current = null;
        setTokenRedeemed(sig.tokenRedeemed);
        setAnswerReceived(sig.reply?.type === "answer");
        setSession(sig.session);
        setStatus("connected");
      } catch (err) {
        if (canceled) return;
        setError(err instanceof Error ? err.message : "Could not open Live Screen");
        setStatus("error");
      }
    };

    start().catch(() => undefined);

    return () => {
      canceled = true;
      closeActive().catch(() => undefined);
    };
  }, [active, client, closeActive, vmId]);

  const takeOver = useCallback(async () => {
    const sid = sessionIdRef.current;
    const vid = viewerIdRef.current;
    if (!client || !sid || !vid) return;
    setBusy(true);
    setError(null);
    try {
      const res = await client.takeoverScreenSession(sid, {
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
  }, [client]);

  const handBack = useCallback(async () => {
    const sid = sessionIdRef.current;
    const vid = viewerIdRef.current;
    if (!client || !sid || !vid) return;
    setBusy(true);
    setError(null);
    try {
      const res = await client.handbackScreenSession(sid, { viewerId: vid });
      setSession(res.session);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not hand back control");
    } finally {
      setBusy(false);
    }
  }, [client]);

  const disconnect = useCallback(async () => {
    await closeActive();
    setStatus("disconnected");
  }, [closeActive]);

  return {
    status,
    session,
    controlState: session?.controlState ?? "observing",
    transport,
    tokenRedeemed,
    answerReceived,
    remoteStream,
    error,
    busy,
    takeOver,
    handBack,
    disconnect,
  };
}
