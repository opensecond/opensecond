// Home page motion: the desktop and phone layouts each reveal on scroll; the chat replays, the swipe dots follow.
((root) => {
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  // fade up each block the first time it scrolls into view; siblings follow one another
  const picks = [...root.querySelectorAll('section.wrap>.eb, section.wrap>h2, .step, .use, .safe, .tk, .price, .cost .big, .plans, .st, .faq>div>h2, .qa, .end h2, .end .big, .end .cta')];
  const seen = new Map();
  picks.forEach((el) => { const i = seen.get(el.parentElement) ?? 0; seen.set(el.parentElement, i + 1); el.dataset.mi = i; el.classList.add('rv'); });
  const io = new IntersectionObserver((es) => es.forEach((e) => {
    if (!e.isIntersecting) return;
    io.unobserve(e.target);
    e.target.style.transitionDelay = Math.min(+e.target.dataset.mi, 6) * 0.1 + 's';
    e.target.classList.add('in');
  }), { rootMargin: '0px 0px -8% 0px' });
  picks.forEach((el) => (still ? el.classList.add('in') : io.observe(el)));
  // replay the chat: ask, answer, tap, booked
  if (still) return;
  let chat = root.querySelector('.chat');
  setInterval(() => { const c = chat.cloneNode(true); c.style.animation = 'none'; chat.replaceWith(c); chat = c; }, 11000);
})(document.querySelector('#main > .d-only'));
((root) => {
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const picks = [...root.querySelectorAll('section:not(.hero)>*:not(.swipe):not(.marq), .card, .sp, .tk, details')];
  picks.forEach((el) => el.classList.add('rv'));
  const io = new IntersectionObserver((es) => es.forEach((e) => { if (e.isIntersecting) { io.unobserve(e.target); e.target.classList.add('in'); } }), { rootMargin: '0px 0px -8% 0px' });
  picks.forEach((el) => (still ? el.classList.add('in') : io.observe(el)));
  // the dots follow the swipe
  const sw = root.querySelector('.swipe'), dots = [...root.querySelectorAll('.dots i')];
  sw.addEventListener('scroll', () => { const i = Math.round(sw.scrollLeft / 284); dots.forEach((d, k) => d.style.cssText = k === i ? 'width:18px;background:var(--color-ink)' : 'width:6px;background:var(--color-line-3)'); }, { passive: true });
})(document.querySelector('#main > .p-only'));
