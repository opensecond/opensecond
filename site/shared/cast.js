// The cast: the five official OpenSecond characters with their signature hairstyles and gradients.
// [data-face="sun|inbox|calendar|bills|travel"] draws one, data-state sets its expression:
// idle, thinking, working, waiting, done or sleep. They are decoration: whatever a face says, words nearby say too.
// Looks and timings are in warm.css; all movement stops under prefers-reduced-motion.
const BODY_PATH = "M0 -35 A35 35 0 1 1 0 35 A35 35 0 1 1 0 -35Z";

// Official palette stops and signature hairstyle paths (Favourites: A1, A2, B3, D4, C5).
const CAST = {
  sun: {
    body: ["#ffc771", "#ffb84d", "#fdb24b"],
    hair: ["#f59941", "#f08a3c"],
    hairPath: "M-11 -29 Q-23 -48 -10 -41 L-6 -38 C-10 -54 0 -55 2 -40 C14 -53 16 -44 8 -30Z",
  },
  inbox: {
    body: ["#ffa792", "#ff8d7a", "#fb8674"],
    hair: ["#e86a5b", "#dd5a4c"],
    hairPath: "M-34 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0ZM12 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z",
  },
  calendar: {
    body: ["#9ed0f0", "#7cc4f8", "#74bdf4"],
    hair: ["#53a0e4", "#3f8fdb"],
    hairPath: "M-15 -29 Q-18 -41 -4 -44 Q12 -46 16 -51 C20 -57 23 -39 8 -33 L2 -30Z",
  },
  bills: {
    body: ["#a0dfb9", "#7fd9ae", "#76d3a7"],
    hair: ["#4db88b", "#36a97a"],
    hairPath: "M-2 -28 Q-1 -52 20 -52 C22 -41 13 -35 3 -35 L3 -27 Z M1 -30 Q-18 -30 -19 -45 Q-2 -46 1 -30Z",
  },
  travel: {
    body: ["#cbbaf0", "#b9a7f8", "#b19ff5"],
    hair: ["#927de6", "#7f69de"],
    hairPath: "M-20 -35 C-7 -48 12 -53 27 -45 C34 -40 20 -44 13 -40 C26 -41 31 -36 31 -33 Q15 -41 -20 -35Z",
  },
};

let seq = 0;

const eye = (x) =>
  `<g class="lid"><ellipse cx="${x}" cy="-2" rx="5.2" ry="6.6"/><ellipse class="spark" cx="${x - 1.7}" cy="-4.6" rx="1.86" ry="1.86"/></g>`;

const draw = ({ body, hair, hairPath }) => {
  const id = `cf${seq++}`;
  return (
    `<svg viewBox="-64 -72 128 110" aria-hidden="true" focusable="false">` +
    `<defs>` +
    `<radialGradient id="${id}b" cx="27%" cy="21%" r="81%"><stop offset="0" stop-color="${body[0]}"/><stop offset="0.5" stop-color="${body[1]}"/><stop offset="1" stop-color="${body[2]}"/></radialGradient>` +
    `<linearGradient id="${id}h" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${hair[0]}"/><stop offset="1" stop-color="${hair[1]}"/></linearGradient>` +
    `</defs>` +
    `<g class="hopper"><g class="body"><g class="head">` +
    `<path d="${hairPath}" fill="url(#${id}h)"/>` +
    `<path d="${BODY_PATH}" fill="url(#${id}b)"/>` +
    `<g class="open"><g class="gaze">${eye(-11.5)}${eye(11.5)}</g></g>` +
    `<path class="happy" d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1"/>` +
    `<path class="shut" d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2"/>` +
    `</g></g></g>` +
    `<g class="dots deep"><circle cx="33" cy="-39" r="3"/><circle cx="42" cy="-48" r="4.4"/><circle cx="54" cy="-58" r="6"/></g>` +
    `<text class="ask deep" x="38" y="-36">?</text>` +
    `<g class="zz deep"><text x="33" y="-36" font-size="19">z</text><text x="46" y="-50" font-size="26">z</text></g></svg>`
  );
};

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
