import { toolHintFor as sharedToolHintFor, type TurnPhaseInput } from "@opensecond/client-live/workingTurns";

export {
  LONG_TURN_MS,
  TOOL_HINT_DELAY_MS,
  TYPING_DEBOUNCE_MS,
  WORKING_FACES,
  groupLabel,
  liveDetails,
  splitAttributedLiveTurns as splitLiveTurns,
  stackFaces,
  typingCaption,
  workingNames,
  type AttributedLive,
  type AttributedWorkingTurn as WorkingTurn,
  type LiveDetails,
} from "@opensecond/client-live/workingTurns";

/** Plain lowercase tool hint shown after >400ms, or null when only generic `"Thinking"` / `"Working"` is present. */
export function toolHintFor(live: TurnPhaseInput & { text?: string }): string | null {
  return sharedToolHintFor(live);
}
