// Morning or Evening. The page opens in the visitor's own light or dark setting and follows it if it changes. Once
// they use the switch, their choice is kept in this browser's local storage and never leaves it. Loaded in <head>
// before paint so there is no flash.
(() => {
  const root = document.documentElement;
  const key = "opensecond-theme";
  const system = matchMedia("(prefers-color-scheme: dark)");
  let saved = null;
  function read(value) { return value === "light" || value === "dark" ? value : null; }
  try { saved = read(localStorage.getItem(key)); } catch { /* storage blocked: follow the system */ }

  const isDark = () => (saved ? saved === "dark" : system.matches);

  function apply() {
    const dark = isDark();
    root.dataset.theme = dark ? "dark" : "light";
    root.style.colorScheme = dark ? "dark" : "light";
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta && document.body) {
      const style = getComputedStyle(root);
      const paper = (style.getPropertyValue("--color-paper") || style.getPropertyValue("--paper")).trim();
      if (paper) meta.content = paper;
    }
    for (const b of document.querySelectorAll("[data-theme-toggle]")) {
      // A switch keeps one name and changes its state; a plain button says what pressing it does.
      if (b.getAttribute("role") === "switch") {
        b.setAttribute("aria-checked", String(dark));
        continue;
      }
      const label = dark ? "Switch to Morning" : "Switch to Evening";
      b.removeAttribute("aria-pressed");
      if (b.dataset.themeToggle === "icon") {
        b.setAttribute("aria-label", label);
        b.title = label;
      } else {
        b.textContent = label;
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
  system.addEventListener("change", () => { if (!saved) apply(); });
  // Another tab of this site switched: follow it.
  addEventListener("storage", (e) => {
    if (e.key !== key && e.key !== null) return;
    saved = read(e.newValue);
    apply();
  });

  let fading = 0;
  document.addEventListener("click", (e) => {
    const btn = e.target instanceof Element ? e.target.closest("[data-theme-toggle]") : null;
    if (!btn) return;
    saved = isDark() ? "light" : "dark";
    try { localStorage.setItem(key, saved); } catch { /* not kept, still switched */ }
    // The light changes slowly only when someone asks for it, never while a page loads (warm.css, html.is-turning).
    root.classList.add("is-turning");
    clearTimeout(fading);
    fading = setTimeout(() => root.classList.remove("is-turning"), 900);
    apply();
  });
})();
