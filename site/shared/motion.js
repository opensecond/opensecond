// Inner-page motion: hero entrance, fade-up on scroll, and the download steps.
(() => {
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const h1 = document.querySelector('h1');
  if (h1 && !still) h1.parentElement.classList.add('m-hero');
  // fade up each block the first time it scrolls into view; siblings follow one another
  const picks = [...document.querySelectorAll('section.wrap > *, .sfc, .spc, .pl, .qa, .rr, .code, .tbl tbody tr, .pc, .ss')]
    .filter((el) => !el.closest('.m-hero') && !el.closest('header') && !el.closest('footer'));
  const seen = new Map();
  for (const el of picks) {
    const k = el.parentElement, i = seen.get(k) ?? 0;
    seen.set(k, i + 1);
    el.dataset.mi = i;
    el.classList.add('m-rv');
    if (el.matches('.sfc, .spc, .pl')) el.classList.add('m-lift');
  }
  const io = new IntersectionObserver((es) => es.forEach((e) => {
    if (!e.isIntersecting) return;
    io.unobserve(e.target);
    const el = e.target;
    el.style.transitionDelay = Math.min(+el.dataset.mi, 6) * 0.09 + 's';
    el.classList.add('in');
    el.addEventListener('transitionend', () => { el.style.transitionDelay = ''; }, { once: true });
  }), { rootMargin: '0px 0px -6% 0px' });
  picks.forEach((el) => (still ? el.classList.add('in') : io.observe(el)));
  // download: the three steps light up in turn, then start over
  const rows = [...document.querySelectorAll('.rr')];
  if (rows.length && !still) {
    const set = (n) => rows.forEach((r, i) => {
      r.classList.toggle('m-on', i === n);
      const b = r.querySelector('.badge');
      if (b) { b.dataset.tone = i < n ? 'ok' : 'neutral'; b.dataset.check = String(i < n); }
    });
    let n = 0;
    setInterval(() => { set(n); n = (n + 1) % (rows.length + 1); }, 1600);
  }
})();
