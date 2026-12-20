// Home: the team in the hero. Pick someone in the village and they come to the card to tell you what they're on;
// whoever was there goes back to their spot. Every question is a real one: answer it, and they answer back.
import { become, hop, setState } from "./cast.js?v=0da3dec1d1";

const visit = document.querySelector("[data-talk]");
if (visit) {
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const peek = visit.querySelector("[data-talk-face]");
  const mate = (who) => document.querySelector(`[data-agent="${who}"]`);
  const panel = (who) => visit.querySelector(`[data-panel="${who}"]`);
  const team = new Map();
  for (const el of visit.querySelectorAll("[data-panel]")) {
    const home = mate(el.dataset.panel).querySelector("[data-face]");
    const line = el.querySelector("[data-talk-line]");
    const pill = mate(el.dataset.panel).querySelector("[data-pill]");
    team.set(el.dataset.panel, { home, line, pill, question: line.textContent, job: pill.textContent, atWork: home.dataset.state, mood: "waiting" });
  }

  const focusIn = (who) => [...panel(who).querySelectorAll("button")].find((b) => !b.closest("[hidden]"))?.focus({ preventScroll: true });

  function pick(who) {
    const before = visit.dataset.on;
    if (who === before || !team.has(who)) return;
    visit.dataset.on = who;
    panel(before).classList.remove("is-on");
    panel(who).classList.add("is-on");
    mate(before).hidden = false;
    mate(who).hidden = true;
    become(peek, team.get(who).home.dataset.face);
    setState(peek, team.get(who).mood);
    focusIn(who);
    if (still.matches) return;
    peek.animate([{ transform: "translateY(74%)" }, { transform: "none" }], { duration: 520, easing: "cubic-bezier(.2,1.2,.4,1)" });
    mate(before).animate([{ opacity: 0, transform: "translateY(10px) scale(.8)" }, { opacity: 1, transform: "none" }], { duration: 420, easing: "cubic-bezier(.2,1.2,.4,1)" });
  }

  // `mood` is the face they make: waiting (still asking), done (pleased) or idle (fine, later).
  function answer(who, text, mood, job, asked) {
    const one = team.get(who);
    const [choices, again] = ["choices", "again"].map((k) => panel(who).querySelector(`[data-talk-${k}]`));
    one.line.textContent = text;
    one.pill.textContent = job || one.job;
    one.mood = mood;
    choices.hidden = mood !== "waiting";
    again.hidden = mood === "waiting";
    for (const b of choices.children) b.hidden = b === asked;
    setState(one.home, mood === "waiting" ? one.atWork : mood);
    setState(peek, mood);
    if (mood === "done") hop(peek);
    focusIn(who);
  }

  document.querySelector(".team").addEventListener("click", (e) => {
    const b = e.target instanceof Element ? e.target.closest("[data-agent]") : null;
    if (b) pick(b.dataset.agent);
  });
  visit.addEventListener("click", (e) => {
    const b = e.target instanceof Element ? e.target.closest("button") : null;
    const who = visit.dataset.on;
    if (!b) return;
    if (b.dataset.go) pick(b.dataset.go);
    else if ("again" in b.dataset) answer(who, team.get(who).question, "waiting");
    else if (b.dataset.say) answer(who, b.dataset.say, b.dataset.then, b.dataset.pill, b.dataset.then === "waiting" ? b : null);
  });
}
