import { useState } from "react";
import { CastTile, Icon, type TeammateRole } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddTeammateAsk } from "../AddTeammateAsk.tsx";
import "./multiAgent.css";

/** A teammate with something to say that it holds until you ask (W4.3). */
export interface RaisedHand {
  id: string;
  name: string;
  role: TeammateRole;
  /** "found something", "has a different view". */
  what: string;
  /** Its own chat, where "Hear it" takes you. */
  room: number;
}

const DEMO_HANDS: readonly RaisedHand[] = [
  { id: "coder", name: "Coder", role: "coder", what: "found something", room: 11 },
  { id: "everyday", name: "Everyday", role: "everyday", what: "has a different view", room: 13 },
];

/**
 * Over the composer in a chat with several teammates (W4.3, browser preview only): the ask to add the teammate you just
 * @mentioned, and the raised hands of teammates who have something to say and stay quiet until you ask.
 */
export function MultiAgentDock({ roomName }: { roomName: string }) {
  const store = useWorkspaceStoreApi();
  const [asking, setAsking] = useState(true);
  return (
    <div className="ma-dock" data-testid="multi-agent-dock">
      {asking && (
        <AddTeammateAsk name="Guard" role="guard" channelLabel={roomName} onOnce={() => setAsking(false)} onAdd={() => setAsking(false)} />
      )}
      <div className="ma-hands" role="group" aria-label="Raised hands" data-testid="raised-hands">
        <span className="ma-hand-ic" aria-hidden="true">
          <Icon name="hand" className="h-[18px] w-[18px]" />
        </span>
        {DEMO_HANDS.map((h) => (
          <button
            key={h.id}
            type="button"
            className="ma-chip face"
            data-testid={`raised-hand-${h.id}`}
            onClick={() => store.getState().navigate({ kind: "room", roomId: h.room })}
          >
            <CastTile role={h.role} size={22} radius={7} />
            <b>{h.name}</b> {h.what} · <u>Hear it</u>
          </button>
        ))}
        <span className="ma-quiet">Quiet until you ask</span>
      </div>
    </div>
  );
}
