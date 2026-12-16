// Dark is the default theme. A visitor can switch to light with the theme toggle; the choice is kept in this
// browser's local storage and never leaves it. Loaded in <head> before paint so there is no flash.
(() => {
  const root = document.documentElement;
  const key = "opensecond-theme";
  let dark = true;
  try {
    const saved = localStorage.getItem(key);
    if (saved === "light") dark = false;
    else if (saved === "dark") dark = true;
  } catch { /* storage blocked: keep dark default */ }

  function apply() {
    root.dataset.theme = dark ? "dark" : "light";
    root.style.colorScheme = dark ? "dark" : "light";
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta) meta.content = dark ? "#000000" : "#ffffff";
    for (const b of document.querySelectorAll("[data-theme-toggle]")) {
      const nextLabel = dark ? "Light mode" : "Dark mode";
      b.setAttribute("aria-pressed", String(!dark));
      if (b.dataset.themeToggle === "icon") {
        b.setAttribute("aria-label", `Switch to ${nextLabel.toLowerCase()}`);
        b.title = `Switch to ${nextLabel.toLowerCase()}`;
      } else {
        b.textContent = nextLabel;
      }
    }
  }

  // Scrollbars that occupy layout space get custom styling in Safari (site.css, html.sb-classic), leaving overlay
  // scrollbars untouched on macOS.
  function scrollbars() {
    const probe = document.createElement("div");
    probe.style.cssText = "position:absolute;top:-200px;width:80px;height:80px;overflow:scroll";
    document.body.appendChild(probe);
    root.classList.toggle("sb-classic", probe.offsetWidth - probe.clientWidth > 0);
    probe.remove();
  }

  apply();
  document.addEventListener("DOMContentLoaded", () => {
    apply();
    scrollbars();
  });
  document.addEventListener("click", (e) => {
    const btn = e.target instanceof Element ? e.target.closest("[data-theme-toggle]") : null;
    if (!btn) return;
    dark = !dark;
    try { localStorage.setItem(key, dark ? "dark" : "light"); } catch { /* not persisted, still switched */ }
    apply();
  });
})();
