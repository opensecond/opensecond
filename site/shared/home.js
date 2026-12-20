// Home: the question in the hero is a real one. Answer it, and the assistant answers back.
import { hop, setState } from "./cast.js?v=a02849cd63";

const talk = document.querySelector("[data-talk]");
if (talk) {
  const face = document.querySelector("[data-talk-face]");
  const line = talk.querySelector("[data-talk-line]");
  const choices = talk.querySelector("[data-talk-choices]");
  const again = talk.querySelector("[data-talk-again]");
  const question = line.textContent;

  const answer = (text, state) => {
    line.textContent = text;
    choices.hidden = state !== "waiting";
    again.hidden = state === "waiting";
    setState(face, state);
    (state === "waiting" ? choices : again).querySelector("button").focus({ preventScroll: true });
  };
  talk.addEventListener("click", (e) => {
    const say = e.target instanceof Element ? e.target.closest("[data-say]")?.dataset.say : null;
    if (say === "yes") {
      answer("Booked for Tuesday at 9 AM. I'll remind you the night before to bring your photos.", "done");
      hop(face);
    } else if (say === "no") answer("No problem. I'll ask you again on Thursday.", "idle");
    else if (say === "again") answer(question, "waiting");
  });
}
