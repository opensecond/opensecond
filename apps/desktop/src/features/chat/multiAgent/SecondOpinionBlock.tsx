import { useState } from "react";
import { CastTile, Icon, Markdown } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import "./multiAgent.css";

/** A teammate's second opinion on an answer (W4.3): who gave it, who asked, and what it says. */
export interface SecondOpinionBlock {
  teammate: { id: string; name: string };
  /** Who asked for it ("you"). */
  askedBy?: string | null;
  /** Markdown. */
  text: string;
}

/**
 * The chips under an answer ("Second opinion", "Why?") and the second opinion they open. Both views stay in the thread;
 * going with one says so in the chat.
 */
export function SecondOpinionCard({ block, roomId }: { block: SecondOpinionBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  const lead = useWorkspace((s) => s.state?.emberName?.name?.trim() || "OpenSecond");
  const [open, setOpen] = useState(true);
  const [chosen, setChosen] = useState<string | null>(null);
  const who = block.teammate.name;
  const send = (text: string) =>
    void store
      .getState()
      .sendPrompt(roomId, text)
      .catch(() => undefined);
  const go = (name: string) => {
    setChosen(name);
    send(name === lead ? `Let\u2019s go with your answer, ${lead}.` : `Let\u2019s go with ${name}\u2019s view.`);
  };

  return (
    <div data-testid="second-opinion">
      <div className="ma-chips">
        <button
          type="button"
          className="ma-chip"
          aria-expanded={open}
          data-testid="second-opinion-toggle"
          onClick={() => setOpen((o) => !o)}
        >
          <Icon name="users" className="h-4 w-4" aria-hidden="true" />
          <b>Second opinion</b>
        </button>
        <button type="button" className="ma-chip" data-testid="second-opinion-why" onClick={() => send("Why?")}>
          <Icon name="sparkles" className="h-4 w-4" aria-hidden="true" />
          <u>Why?</u>
        </button>
      </div>
      {open && (
        <section className="ma-card" aria-label={`Second opinion from ${who}`}>
          <div className="ma-card-h">
            <CastTile role={castRoleFor(block.teammate)} size={24} radius={7} />
            <b>Second opinion from {who}</b>
            {block.askedBy && <span>asked by {block.askedBy}</span>}
          </div>
          <div className="ma-card-body">
            <Markdown source={block.text} />
          </div>
          <div className="ma-acts">
            <button
              type="button"
              className="ma-btn"
              aria-pressed={chosen === lead}
              data-testid="second-opinion-lead"
              onClick={() => go(lead)}
            >
              Go with {lead}
            </button>
            <button
              type="button"
              className="ma-btn"
              aria-pressed={chosen === who}
              data-testid="second-opinion-teammate"
              onClick={() => go(who)}
            >
              Go with {who}
            </button>
            <span>Both stay in the thread</span>
          </div>
        </section>
      )}
    </div>
  );
}
