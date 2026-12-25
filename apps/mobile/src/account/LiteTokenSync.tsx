import { useEffect, useRef } from "react";
import { liteTokenForwarder } from "@/services";
import { connectionDiagnosis } from "@/state/connection";
import { useConnection, useSession } from "@/state/hooks";
import { useAccountAuth } from "./accountStatus";

/**
 * Keeps Home holding the account's sign-in token for Ember Lite while this phone is connected and signed in, and takes it
 * back on signing out (src/account/liteToken.ts). Renders nothing.
 */
export function LiteTokenSync() {
  const { isLoaded, isSignedIn, getToken } = useAccountAuth();
  const paired = useSession((s) => s.status === "signedIn");
  const online = useConnection((s) => connectionDiagnosis(s) === "online");
  const connected = paired && online;
  const signedIn = isLoaded && isSignedIn;
  useEffect(() => {
    liteTokenForwarder.update({ connected, signedIn });
  }, [connected, signedIn]);
  // A new token getter after the first: the account's session changed, so Home gets the new one now.
  const getter = useRef(getToken);
  useEffect(() => {
    if (getter.current === getToken) return;
    getter.current = getToken;
    liteTokenForwarder.refresh();
  }, [getToken]);
  useEffect(() => () => liteTokenForwarder.dispose(), []);
  return null;
}
