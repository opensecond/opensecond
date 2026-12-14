// The home page: scroll-in reveals, the plain download buttons, the Presence Orb beside Second's reply, the one
// example card, and the feature showcase.
import "./shared/reveal.js?v=db072a72e6";
import "./shared/download.js?v=db072a72e6";
import { mountAll } from "./shared/orb.js?v=db072a72e6";
import { demo } from "./shared/demo.js?v=db072a72e6";
import { mountShowcase } from "./shared/features.js?v=db072a72e6";

mountAll();
demo(document.querySelector("[data-demo]"));
mountShowcase();
