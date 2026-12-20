// The cast: small characters cut from the OpenSecond mark, one disc and its crescent. Where the crescent sits makes
// the character. [data-face="sun|inbox|calendar|bills|travel"] draws one, data-state sets its expression:
// idle, thinking, working, waiting, done or sleep. They are decoration: whatever a face says, words nearby say too.
// Looks and timings are in warm.css; all movement stops under prefers-reduced-motion.
const CRESCENT = "M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z";

// `lift` stands the character on its feet; `parts` places each crescent, drawn behind the disc.
const CAST = {
  sun: { lift: 0, parts: ["rotate(-6)"] },
  inbox: { lift: 0, parts: ["rotate(-132) translate(12 0) scale(.64)", "rotate(-48) translate(12 0) scale(.64)"] },
  calendar: { lift: 0, parts: ["rotate(180) translate(8 0) scale(.72)", "translate(8 0) scale(.72)"] },
  bills: { lift: -22, parts: ["rotate(90) translate(-6 0)"] },
  travel: { lift: 0, parts: ["rotate(-78) translate(-4 0)"] },
};

const eye = (x) =>
  `<g class="lid"><ellipse cx="${x}" cy="-2" rx="5.2" ry="6.6"/><circle class="spark" cx="${x - 1.7}" cy="-4.6" r="1.9"/></g>`;

const draw = ({ lift, parts }) =>
  `<svg viewBox="-64 -72 128 110" aria-hidden="true" focusable="false"><g class="hopper"><g class="body"><g class="head" transform="translate(0 ${lift})">` +
  parts.map((t) => `<path class="deep" d="${CRESCENT}" transform="${t}"/>`).join("") +
  `<circle class="disc" r="35"/><path class="deep soft" d="${CRESCENT}" transform="rotate(58) translate(-28)"/>` +
  `<g class="open"><g class="gaze">${eye(-11.5)}${eye(11.5)}</g></g>` +
  `<path class="happy" d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1"/>` +
  `<path class="shut" d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2"/>` +
  `</g></g></g>` +
  `<g class="dots deep"><circle cx="33" cy="-39" r="3"/><circle cx="42" cy="-48" r="4.4"/><circle cx="54" cy="-58" r="6"/></g>` +
  `<text class="ask deep" x="38" y="-36">?</text>` +
  `<g class="zz deep"><text x="33" y="-36" font-size="19">z</text><text x="46" y="-50" font-size="26">z</text></g></svg>`;

const still = matchMedia("(prefers-reduced-motion: reduce)");
const onScreen = new Set();
const seen = new IntersectionObserver((entries) => {
  for (const e of entries) {
    if (e.isIntersecting) onScreen.add(e.target);
    else onScreen.delete(e.target);
    e.target.classList.toggle("is-away", !e.isIntersecting);
  }
  if (moved && !still.matches) frame ||= requestAnimationFrame(follow); // the pointer may have moved before they arrived
});

export function hop(el) {
  if (!el || still.matches) return;
  el.classList.remove("is-hop");
  void el.offsetWidth;
  el.classList.add("is-hop");
  clearTimeout(el._hop);
  el._hop = setTimeout(() => el.classList.remove("is-hop"), 780);
}

export function setState(el, state) {
  if (el) el.dataset.state = state;
}

// The same spot, another character: the hero's card is visited by whoever you pick.
export function become(el, face) {
  if (!CAST[face]) return;
  el.dataset.face = face;
  el.innerHTML = draw(CAST[face]);
}

function look(el, x, y) {
  el.style.setProperty("--gx", `${x.toFixed(1)}px`);
  el.style.setProperty("--gy", `${y.toFixed(1)}px`);
}

// The eyes go to the pointer first; the head follows a little later (warm.css).
let px = 0, py = 0, frame = 0, moved = 0;
function follow() {
  frame = 0;
  for (const el of onScreen) {
    const r = el.getBoundingClientRect();
    const dx = px - (r.left + r.width / 2), dy = py - (r.top + r.height * 0.62);
    const d = Math.hypot(dx, dy) || 1, k = Math.min(1, d / 140) * 6;
    look(el, (dx / d) * k, (dy / d) * k * 0.85);
  }
}

export function mountAll(root = document) {
  [...root.querySelectorAll("[data-face]")].forEach((el, i) => {
    const who = CAST[el.dataset.face];
    if (!who || el.firstChild) return;
    el.classList.add("face");
    el.innerHTML = draw(who);
    el.dataset.state ||= "idle";
    el.style.setProperty("--beat", `${(-(i * 1.37) % 4.2).toFixed(2)}s`);
    el.addEventListener("pointerenter", () => hop(el));
    seen.observe(el);
  });
}

addEventListener("pointermove", (e) => {
  if (still.matches || e.pointerType === "touch") return;
  px = e.clientX; py = e.clientY; moved = performance.now();
  frame ||= requestAnimationFrame(follow);
}, { passive: true });

// With no pointer to follow (a phone, or a still hand), one of them glances somewhere now and then.
setInterval(() => {
  if (still.matches || document.hidden || performance.now() - moved < 5000 || !onScreen.size) return;
  const el = [...onScreen][Math.floor(Math.random() * onScreen.size)];
  const a = Math.random() * Math.PI * 2;
  look(el, Math.cos(a) * 5, Math.sin(a) * 3);
}, 1900);

mountAll();
