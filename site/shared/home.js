// Home page motion: scroll reveals, the overnight story card and the feature tabs.
(() => {
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  // reveal on scroll
  const rv = [...document.querySelectorAll('.rv')];
  const io = new IntersectionObserver(es => es.forEach(e => { if (e.isIntersecting) { e.target.classList.add('in'); io.unobserve(e.target); } }), { rootMargin: '0px 0px -8% 0px' });
  rv.forEach(el => still ? el.classList.add('in') : io.observe(el));
  const tilt = document.getElementById('tilt');
  // the night card: clock runs, rows arrive and finish, then the ask lands; loops
  const evs = [...document.querySelectorAll('.ev')], ask = document.querySelector('.askw'), clock = document.getElementById('clock'), bar = document.getElementById('nbar');
  const times = ['11:48 PM','1:40 AM','2:14 AM','6:58 AM','7:00 AM'];
  const show = (n) => { evs.forEach((e,i) => { e.classList.toggle('on', i < n); e.classList.toggle('done', i < n - 1 || n > 3); }); ask.classList.toggle('on', n > 3); clock.textContent = n > 3 ? 'Today, 7:00 AM' : times[n]; bar.style.width = (n / 4 * 100) + '%'; };
  // the page loads on the story's last frame (what a still render or reduced motion shows), then replays it
  show(4);
  if (!still) { let n = 0; const step = () => { show(n); n = n >= 4 ? 0 : n + 1; setTimeout(step, n === 0 ? 5200 : 1400); }; setTimeout(step, 3200); }
  // showcase tabs: auto-advance every 6s, click to choose
  const tabs = [...document.querySelectorAll('.ft')], scenes = [...document.querySelectorAll('.scene')], st = document.getElementById('stitle');
  let cur = 0, timer, auto = !still;
  const pick = (i) => { cur = i; tabs.forEach((t,k) => { t.classList.remove('on'); void t.offsetWidth; t.classList.toggle('on', k === i); }); scenes.forEach((s,k) => s.classList.toggle('on', k === i)); st.textContent = scenes[i].dataset.t; clearTimeout(timer); if (auto) timer = setTimeout(() => pick((cur + 1) % tabs.length), 6000); };
  // a tab the visitor chose stays chosen
  const choose = (i) => { auto = false; pick(i); };
  tabs.forEach((t,i) => { t.addEventListener('click', () => choose(i)); t.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); choose(i); } }); });
  pick(0);
})();
