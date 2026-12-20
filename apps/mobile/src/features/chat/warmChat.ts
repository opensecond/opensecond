import { createContext, useContext } from "react";

/**
 * Whether the conversation on screen is drawn in the warm look's frames (the room provides it from your look): your
 * bubble in warm sand, the assistant's in a hairline card, each with its small tail corner. Elsewhere the chat keeps the
 * theme's own bubbles and its open or framed layout.
 */
export const WarmChat = createContext(false);

/** True inside a room drawn in the warm look. */
export function useWarmChat(): boolean {
  return useContext(WarmChat);
}
