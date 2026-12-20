import { useId } from "react";
import { cn } from "../utils/cn.ts";
import { villageStripVars, type SceneMode } from "./scenery.ts";

/**
 * The village along a ridge that runs behind the Lead's greeting (W1.1): cottages, trees, a moon or sun and drifting
 * clouds, drawn once and coloured by the scene's `--p-*` values, so Morning is sunlit and Evening is twilight with lit
 * windows and stars. Decorative only.
 */
export function VillageStrip({ mode, className }: { mode: SceneMode; className?: string }) {
  const id = useId().replace(/:/g, "");
  return (
    <svg
      viewBox="0 138 1440 240"
      preserveAspectRatio="xMaxYMax slice"
      aria-hidden="true"
      focusable="false"
      data-scene={mode}
      style={villageStripVars(mode)}
      className={cn("block", className)}
    >
      <g className="pl-stars" fill="var(--p-star)">
        <circle cx="464" cy="102" r="1.5" />
        <circle cx="1091" cy="32" r="2" />
        <circle cx="733" cy="93" r="1.1" />
        <circle cx="80" cy="80" r="1.5" />
        <circle cx="154" cy="150" r="2" />
        <circle cx="436" cy="22" r="1.5" />
        <circle cx="602" cy="163" r="2" />
        <circle cx="893" cy="182" r="1.1" />
        <circle cx="688" cy="83" r="1.5" />
        <circle cx="497" cy="196" r="2" />
        <circle cx="1250" cy="60" r="1.5" />
        <circle cx="0" cy="192" r="2" />
        <circle cx="831" cy="173" r="1.1" />
        <circle cx="1033" cy="155" r="1.5" />
        <circle cx="132" cy="194" r="2" />
        <circle cx="927" cy="92" r="1.5" />
        <circle cx="1362" cy="114" r="2" />
        <circle cx="1105" cy="55" r="1.1" />
        <circle cx="1266" cy="30" r="1.5" />
        <circle cx="1242" cy="84" r="2" />
        <circle cx="1357" cy="22" r="1.5" />
        <circle cx="1280" cy="63" r="2" />
        <circle cx="943" cy="155" r="1.1" />
        <circle cx="427" cy="95" r="1.5" />
        <circle cx="503" cy="132" r="2" />
        <circle cx="1318" cy="102" r="1.5" />
        <circle cx="588" cy="176" r="2" />
        <circle cx="1222" cy="184" r="1.1" />
        <circle cx="871" cy="62" r="1.5" />
        <circle cx="543" cy="95" r="2" />
        <circle cx="51" cy="148" r="1.5" />
        <circle cx="1368" cy="30" r="2" />
        <circle cx="828" cy="164" r="1.1" />
        <circle cx="459" cy="28" r="1.5" />
        <circle cx="646" cy="169" r="2" />
        <circle cx="293" cy="201" r="1.5" />
        <circle cx="1365" cy="204" r="2" />
        <circle cx="891" cy="193" r="1.1" />
        <circle cx="1392" cy="107" r="1.5" />
        <circle cx="642" cy="144" r="2" />
        <circle cx="360" cy="212" r="1.5" />
        <circle cx="1275" cy="99" r="2" />
        <circle cx="969" cy="118" r="1.1" />
        <circle cx="1034" cy="91" r="1.5" />
        <circle cx="613" cy="75" r="2" />
        <circle cx="674" cy="108" r="1.5" />
        <circle cx="1002" cy="156" r="2" />
        <circle cx="1315" cy="84" r="1.1" />
        <circle cx="778" cy="211" r="1.5" />
        <circle cx="58" cy="184" r="2" />
        <g className="pl-twinkle">
          <circle cx="860" cy="41" r="1.1" />
          <circle cx="955" cy="205" r="1.1" />
          <circle cx="1431" cy="145" r="1.1" />
          <circle cx="897" cy="94" r="1.1" />
          <circle cx="503" cy="18" r="1.1" />
          <circle cx="652" cy="151" r="1.1" />
          <circle cx="224" cy="136" r="1.1" />
          <circle cx="390" cy="45" r="1.1" />
          <circle cx="205" cy="81" r="1.1" />
          <circle cx="763" cy="56" r="1.1" />
        </g>
      </g>
      <g transform="translate(1086 120)">
        <circle className="pl-halo" r="110" fill="var(--p-halo)" opacity=".26" />
        <circle className="pl-halo" r="76" fill="var(--p-halo)" opacity=".4" />
        <g transform="scale(1.143) translate(-14)">
          <circle r="35" fill="var(--p-sun)" />
          <path d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z" fill="var(--p-moon)" />
        </g>
      </g>
      <g className="pl-drift">
        <g transform="translate(188 132) scale(1)" fill="var(--p-cloud)">
          <circle cx="2" r="16" />
          <circle cx="26" cy="-11" r="23" />
          <circle cx="55" cy="-2" r="18" />
          <rect x="-14" y="-8" width="84" height="24" rx="12" />
        </g>
        <g transform="translate(846 84) scale(0.62)" fill="var(--p-cloud)">
          <circle cx="2" r="16" />
          <circle cx="26" cy="-11" r="23" />
          <circle cx="55" cy="-2" r="18" />
          <rect x="-14" y="-8" width="84" height="24" rx="12" />
        </g>
      </g>
      <g className="pl-drift pl-slow">
        <g transform="translate(468 96) scale(0.7)" fill="var(--p-cloud)">
          <circle cx="2" r="16" />
          <circle cx="26" cy="-11" r="23" />
          <circle cx="55" cy="-2" r="18" />
          <rect x="-14" y="-8" width="84" height="24" rx="12" />
        </g>
        <g transform="translate(1270 196) scale(0.85)" fill="var(--p-cloud)">
          <circle cx="2" r="16" />
          <circle cx="26" cy="-11" r="23" />
          <circle cx="55" cy="-2" r="18" />
          <rect x="-14" y="-8" width="84" height="24" rx="12" />
        </g>
      </g>
      <path d="M0 262Q160 176 330 236T690 208T1040 244T1440 206V440H0Z" fill="var(--p-far)" />
      <rect x="60" y="234" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M62 192L76.4 236Q62 243 47.6 236Z" fill="var(--p-pine)" />
      <rect x="88" y="238" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M90 208L100.8 240Q90 247 79.2 240Z" fill="var(--p-pine)" />
      <rect x="798" y="200" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M800 166L812 202Q800 209 788 202Z" fill="var(--p-pine)" />
      <rect x="826" y="200" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M828 152L844.2 202Q828 209 811.8 202Z" fill="var(--p-pine)" />
      <rect x="1382" y="208" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M1384 164L1399 210Q1384 217 1369 210Z" fill="var(--p-pine)" />
      <rect x="1408" y="208" width="4" height="8" fill="var(--p-trunk)" />
      <path d="M1410 178L1420.8 210Q1410 217 1399.2 210Z" fill="var(--p-pine)" />
      <path d="M0 306Q220 238 460 280T900 268T1440 266V440H0Z" fill="var(--p-mid)" />
      <rect x="57.8" y="286" width="4.3" height="30" fill="var(--p-trunk)" rx="2.16" />
      <circle cx="60" cy="274" r="24" fill="var(--p-tree)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-treed)"
        transform="translate(60 274) rotate(38) scale(0.686) translate(-28)"
      />
      <rect x="100.5" y="285.5" width="3.1" height="21.3" fill="var(--p-trunk)" rx="1.53" />
      <circle cx="102" cy="277" r="17" fill="var(--p-tree2)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-tree2d)"
        transform="translate(102 277) rotate(38) scale(0.486) translate(-28)"
      />
      <rect x="342.1" y="273.5" width="3.8" height="26.3" fill="var(--p-trunk)" rx="1.89" />
      <circle cx="344" cy="263" r="21" fill="var(--p-tree)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-treed)"
        transform="translate(344 263) rotate(38) scale(0.6) translate(-28)"
      />
      <rect x="598.4" y="287" width="3.2" height="22.5" fill="var(--p-trunk)" rx="1.6199999999999999" />
      <circle cx="600" cy="278" r="18" fill="var(--p-tree2)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-tree2d)"
        transform="translate(600 278) rotate(38) scale(0.514) translate(-28)"
      />
      <rect x="843.8" y="272" width="4.3" height="30" fill="var(--p-trunk)" rx="2.16" />
      <circle cx="846" cy="260" r="24" fill="var(--p-tree)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-treed)"
        transform="translate(846 260) rotate(38) scale(0.686) translate(-28)"
      />
      <rect x="1008.5" y="275.5" width="3.1" height="21.3" fill="var(--p-trunk)" rx="1.53" />
      <circle cx="1010" cy="267" r="17" fill="var(--p-tree2)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-tree2d)"
        transform="translate(1010 267) rotate(38) scale(0.486) translate(-28)"
      />
      <rect x="1259.8" y="271.5" width="4.5" height="31.3" fill="var(--p-trunk)" rx="2.25" />
      <circle cx="1262" cy="259" r="25" fill="var(--p-tree)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-treed)"
        transform="translate(1262 259) rotate(38) scale(0.714) translate(-28)"
      />
      <rect x="1304.6" y="280" width="2.9" height="20" fill="var(--p-trunk)" rx="1.44" />
      <circle cx="1306" cy="272" r="16" fill="var(--p-tree2)" />
      <path
        d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
        fill="var(--p-tree2d)"
        transform="translate(1306 272) rotate(38) scale(0.457) translate(-28)"
      />
      <g className="pl-smoke" fill="var(--p-cloud)">
        <circle cx="207.8" cy="214.7" r="3.6" />
        <circle cx="211.8" cy="204.7" r="5" />
        <circle cx="208.8" cy="191.7" r="6.6" />
      </g>
      <rect x="203.2" y="217.9" width="8.4" height="28" fill="var(--p-brick)" rx="1.5" />
      <path d="M150 302V248L188 213L226 248V302Z" fill="var(--p-wall)" />
      <path d="M188 213L226 248V302h-12.2V244.5Z" fill="var(--p-walld)" />
      <path
        d="M142 255.4L188 213L234 255.4"
        fill="none"
        stroke="var(--p-roofa)"
        strokeWidth="9"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path d="M164.4 302v-23a8.4 8.4 0 0 1 16.7 0v23Z" fill="var(--p-door1)" />
      <circle cx="177.1" cy="288.8" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="185.6" y="255" width="33" height="33" rx="10" fill="var(--p-glow)" />
      <rect x="190.6" y="260" width="23" height="23" fill="var(--p-trim)" rx="3.5" />
      <rect x="192.6" y="262" width="19" height="19" fill="var(--p-win)" rx="2" />
      <path d="M202.1 262v19M192.6 271.2h19" stroke="var(--p-trim)" strokeWidth="1.6" />
      <circle cx="188" cy="238.2" r="11.7" fill="var(--p-glow)" className="pl-glow" />
      <circle cx="188" cy="238.2" r="7.7" fill="var(--p-trim)" />
      <circle cx="188" cy="238.2" r="5.7" fill="var(--p-win)" />
      <path d="M182.3 238.2h11.4M188 232.5v11.4" stroke="var(--p-trim)" strokeWidth="1.4" />
      <rect x="258" y="254" width="60" height="42" fill="var(--p-wall)" />
      <rect x="307.2" y="254" width="10.8" height="42" fill="var(--p-walld)" />
      <clipPath id={`${id}-pcb`}>
        <rect x="252" y="218" width="72" height="36" />
      </clipPath>
      <g clipPath={`url(#${id}-pcb)`}>
        <circle cx="288" cy="254" r="36" fill="var(--p-roofb)" />
        <path
          d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
          fill="var(--p-roofbd)"
          transform="translate(288 254) rotate(-8) scale(1.029) translate(-28)"
        />
      </g>
      <path d="M267.6 296v-20.5a7.2 7.2 0 0 1 14.4 0v20.5Z" fill="var(--p-door2)" />
      <circle cx="278.5" cy="284.4" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="283.4" y="258.8" width="30" height="31" rx="10" fill="var(--p-glow)" />
      <rect x="288.4" y="263.8" width="20" height="21" fill="var(--p-trim)" rx="3.5" />
      <rect x="290.4" y="265.8" width="16" height="17" fill="var(--p-win)" rx="2" />
      <path d="M298.4 265.8v17M290.4 273.9h16" stroke="var(--p-trim)" strokeWidth="1.6" />
      <path d="M486 304V256L516 228.4L546 256V304Z" fill="var(--p-wall)" />
      <path d="M516 228.4L546 256V304h-9.6V253.2Z" fill="var(--p-walld)" />
      <path
        d="M478 263.4L516 228.4L554 263.4"
        fill="none"
        stroke="var(--p-roofc)"
        strokeWidth="9"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path d="M520.2 304v-21.2a6.6 6.6 0 0 1 13.2 0v21.2Z" fill="var(--p-door3)" />
      <circle cx="530.2" cy="292.3" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="487.4" y="260.5" width="31" height="32" rx="10" fill="var(--p-glow)" />
      <rect x="492.4" y="265.5" width="21" height="22" fill="var(--p-trim)" rx="3.5" />
      <rect x="494.4" y="267.5" width="17" height="18" fill="var(--p-win)" rx="2" />
      <path d="M502.9 267.5v18M494.4 276.2h17" stroke="var(--p-trim)" strokeWidth="1.6" />
      <rect x="732.4" y="214.4" width="10.1" height="29.4" fill="var(--p-brick)" rx="1.5" />
      <path d="M668 306V246L714 209.2L760 246V306Z" fill="var(--p-wall)" />
      <path d="M714 209.2L760 246V306h-14.7V242.3Z" fill="var(--p-walld)" />
      <path
        d="M660 253.4L714 209.2L768 253.4"
        fill="none"
        stroke="var(--p-roofb)"
        strokeWidth="9"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path d="M703.9 306v-24.7a10.1 10.1 0 0 1 20.2 0v24.7Z" fill="var(--p-door1)" />
      <circle cx="719.3" cy="291.4" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="670.2" y="254.6" width="32" height="34" rx="10" fill="var(--p-glow)" />
      <rect x="675.2" y="259.6" width="22" height="24" fill="var(--p-trim)" rx="3.5" />
      <rect x="677.2" y="261.6" width="18" height="20" fill="var(--p-win)" rx="2" />
      <path d="M686.2 261.6v20M677.2 271.2h18" stroke="var(--p-trim)" strokeWidth="1.6" />
      <rect className="pl-glow" x="725.4" y="254.6" width="32" height="34" rx="10" fill="var(--p-glow)" />
      <rect x="730.4" y="259.6" width="22" height="24" fill="var(--p-trim)" rx="3.5" />
      <rect x="732.4" y="261.6" width="18" height="20" fill="var(--p-win)" rx="2" />
      <path d="M741.4 261.6v20M732.4 271.2h18" stroke="var(--p-trim)" strokeWidth="1.6" />
      <circle cx="714" cy="235.7" r="12.9" fill="var(--p-glow)" className="pl-glow" />
      <circle cx="714" cy="235.7" r="8.9" fill="var(--p-trim)" />
      <circle cx="714" cy="235.7" r="6.9" fill="var(--p-win)" />
      <path d="M707.1 235.7h13.8M714 228.8v13.8" stroke="var(--p-trim)" strokeWidth="1.4" />
      <rect x="900" y="258" width="58" height="40" fill="var(--p-wall)" />
      <rect x="947.6" y="258" width="10.4" height="40" fill="var(--p-walld)" />
      <clipPath id={`${id}-pcc`}>
        <rect x="894" y="223" width="70" height="35" />
      </clipPath>
      <g clipPath={`url(#${id}-pcc)`}>
        <circle cx="929" cy="258" r="35" fill="var(--p-roofa)" />
        <path
          d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
          fill="var(--p-roofad)"
          transform="translate(929 258) rotate(-8) scale(1) translate(-28)"
        />
      </g>
      <path d="M933.6 298v-19.4a7 7 0 0 1 13.9 0v19.4Z" fill="var(--p-door2)" />
      <circle cx="944.2" cy="286.9" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="902.3" y="261.4" width="30" height="31" rx="10" fill="var(--p-glow)" />
      <rect x="907.3" y="266.4" width="20" height="21" fill="var(--p-trim)" rx="3.5" />
      <rect x="909.3" y="268.4" width="16" height="17" fill="var(--p-win)" rx="2" />
      <path d="M917.3 268.4v17M909.3 276.6h16" stroke="var(--p-trim)" strokeWidth="1.6" />
      <g className="pl-smoke" fill="var(--p-cloud)">
        <circle cx="1157.3" cy="208" r="3.6" />
        <circle cx="1161.3" cy="198" r="5" />
        <circle cx="1158.3" cy="185" r="6.6" />
      </g>
      <rect x="1152.6" y="211.1" width="8.6" height="28.7" fill="var(--p-brick)" rx="1.5" />
      <path d="M1098 298V242L1137 206.1L1176 242V298Z" fill="var(--p-wall)" />
      <path d="M1137 206.1L1176 242V298h-12.5V238.4Z" fill="var(--p-walld)" />
      <path
        d="M1090 249.4L1137 206.1L1184 249.4"
        fill="none"
        stroke="var(--p-roofc)"
        strokeWidth="9"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path d="M1144 298v-23.9a8.6 8.6 0 0 1 17.2 0v23.9Z" fill="var(--p-door2)" />
      <circle cx="1157.1" cy="284.4" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="1101.9" y="249.6" width="34" height="34" rx="10" fill="var(--p-glow)" />
      <rect x="1106.9" y="254.6" width="24" height="24" fill="var(--p-trim)" rx="3.5" />
      <rect x="1108.9" y="256.6" width="20" height="20" fill="var(--p-win)" rx="2" />
      <path d="M1118.9 256.6v20M1108.9 266.2h20" stroke="var(--p-trim)" strokeWidth="1.6" />
      <circle cx="1137" cy="232" r="11.8" fill="var(--p-glow)" className="pl-glow" />
      <circle cx="1137" cy="232" r="7.8" fill="var(--p-trim)" />
      <circle cx="1137" cy="232" r="5.8" fill="var(--p-win)" />
      <path d="M1131.2 232h11.7M1137 226.1v11.7" stroke="var(--p-trim)" strokeWidth="1.4" />
      <rect x="1336" y="250" width="60" height="42" fill="var(--p-wall)" />
      <rect x="1385.2" y="250" width="10.8" height="42" fill="var(--p-walld)" />
      <clipPath id={`${id}-pcd`}>
        <rect x="1330" y="214" width="72" height="36" />
      </clipPath>
      <g clipPath={`url(#${id}-pcd)`}>
        <circle cx="1366" cy="250" r="36" fill="var(--p-roofb)" />
        <path
          d="M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z"
          fill="var(--p-roofbd)"
          transform="translate(1366 250) rotate(-8) scale(1.029) translate(-28)"
        />
      </g>
      <path d="M1345.6 292v-20.5a7.2 7.2 0 0 1 14.4 0v20.5Z" fill="var(--p-door3)" />
      <circle cx="1356.5" cy="280.4" r="1.3" fill="var(--p-trim)" />
      <rect className="pl-glow" x="1361.4" y="254.8" width="30" height="31" rx="10" fill="var(--p-glow)" />
      <rect x="1366.4" y="259.8" width="20" height="21" fill="var(--p-trim)" rx="3.5" />
      <rect x="1368.4" y="261.8" width="16" height="17" fill="var(--p-win)" rx="2" />
      <path d="M1376.4 261.8v17M1368.4 269.9h16" stroke="var(--p-trim)" strokeWidth="1.6" />
      <circle cx="1366" cy="234.9" r="11.4" fill="var(--p-glow)" className="pl-glow" />
      <circle cx="1366" cy="234.9" r="7.4" fill="var(--p-trim)" />
      <circle cx="1366" cy="234.9" r="5.4" fill="var(--p-win)" />
      <path d="M1360.6 234.9h10.8M1366 229.5v10.8" stroke="var(--p-trim)" strokeWidth="1.4" />
      <circle className="pl-glow" cx="450" cy="260" r="17" fill="var(--p-glow)" />
      <path d="M450 302v-36" stroke="var(--p-post)" strokeWidth="2.6" strokeLinecap="round" />
      <circle cx="450" cy="260" r="5" fill="var(--p-lamp)" />
      <circle className="pl-glow" cx="800" cy="262" r="17" fill="var(--p-glow)" />
      <path d="M800 304v-36" stroke="var(--p-post)" strokeWidth="2.6" strokeLinecap="round" />
      <circle cx="800" cy="262" r="5" fill="var(--p-lamp)" />
      <circle className="pl-glow" cx="1206" cy="254" r="17" fill="var(--p-glow)" />
      <path d="M1206 296v-36" stroke="var(--p-post)" strokeWidth="2.6" strokeLinecap="round" />
      <circle cx="1206" cy="254" r="5" fill="var(--p-lamp)" />
      <path d="M0 338Q300 286 640 314T1440 296V440H0Z" fill="var(--p-near)" />
      <path d="M0 396Q360 352 760 372T1440 356V440H0Z" fill="var(--p-front)" />
      <g fill="var(--p-flower)">
        <circle cx="336" cy="398.1" r="2" />
        <circle cx="630" cy="414.4" r="2.6" />
        <circle cx="721" cy="418.1" r="1.6" />
        <circle cx="242" cy="436.2" r="2" />
        <circle cx="803" cy="434.3" r="2.6" />
        <circle cx="720" cy="411.5" r="1.6" />
        <circle cx="153" cy="398.2" r="2" />
        <circle cx="728" cy="397.2" r="2.6" />
        <circle cx="555" cy="392.9" r="1.6" />
        <circle cx="784" cy="395.8" r="2" />
        <circle cx="43" cy="419.2" r="2.6" />
        <circle cx="821" cy="434.9" r="1.6" />
        <circle cx="69" cy="413.2" r="2" />
        <circle cx="1375" cy="405" r="2.6" />
        <circle cx="532" cy="418.7" r="1.6" />
        <circle cx="774" cy="401.4" r="2" />
        <circle cx="334" cy="415.4" r="2.6" />
        <circle cx="723" cy="434.7" r="1.6" />
        <circle cx="310" cy="419.1" r="2" />
        <circle cx="877" cy="433.3" r="2.6" />
        <circle cx="1292" cy="420.1" r="1.6" />
        <circle cx="1029" cy="400.1" r="2" />
        <circle cx="96" cy="392.1" r="2.6" />
        <circle cx="684" cy="409.3" r="1.6" />
        <circle cx="235" cy="437.6" r="2" />
        <circle cx="1165" cy="425.2" r="2.6" />
        <circle cx="23" cy="425" r="1.6" />
        <circle cx="68" cy="420.1" r="2" />
        <circle cx="661" cy="408.2" r="2.6" />
        <circle cx="1376" cy="419" r="1.6" />
        <circle cx="612" cy="432.1" r="2" />
        <circle cx="775" cy="430.7" r="2.6" />
        <circle cx="354" cy="420.1" r="1.6" />
        <circle cx="893" cy="436.5" r="2" />
        <circle cx="513" cy="430.8" r="2.6" />
        <circle cx="192" cy="397.1" r="1.6" />
        <circle cx="728" cy="397" r="2" />
        <circle cx="477" cy="402.4" r="2.6" />
        <circle cx="1176" cy="395.4" r="1.6" />
        <circle cx="1247" cy="395.1" r="2" />
        <circle cx="1369" cy="422.9" r="2.6" />
        <circle cx="1275" cy="405.5" r="1.6" />
        <circle cx="1417" cy="413.4" r="2" />
        <circle cx="505" cy="436.3" r="2.6" />
        <circle cx="689" cy="404" r="1.6" />
        <circle cx="96" cy="417.8" r="2" />
        <circle cx="682" cy="419.2" r="2.6" />
        <circle cx="441" cy="395.5" r="1.6" />
        <circle cx="450" cy="419.9" r="2" />
        <circle cx="818" cy="420.5" r="2.6" />
        <circle cx="805" cy="392.7" r="1.6" />
        <circle cx="1401" cy="408.8" r="2" />
      </g>
    </svg>
  );
}
