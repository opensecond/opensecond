// The home page: scroll-in reveals, the plain download buttons, the Presence Orb beside Second's reply, the one
// example card, and the feature showcase.
import "./shared/reveal.js?v=0320276b78";
import "./shared/download.js?v=0320276b78";
import { mountAll } from "./shared/orb.js?v=0320276b78";
import { demo } from "./shared/demo.js?v=0320276b78";
import { mountShowcase } from "./shared/features.js?v=0320276b78";

mountAll();
demo(document.querySelector("[data-demo]"));
mountShowcase();
