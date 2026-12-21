import type { CSSProperties } from "react";
import { tokensToCssVars } from "@/design-system/theme/cssTokens.ts";
import "./seatMap.css";

/** Taken seats per row, as the frame draws them: `x` taken, `.` free, `S` the selected seat; a space is the aisle. */
const ROWS: readonly (readonly [number, string])[] = [
  [8, "... x.."],
  [9, "xx. .xx"],
  [10, "x.. ..x"],
  [11, "xx. .xx"],
  [12, "..x ..."],
  [13, "... x.."],
  [14, "..S .x."],
  [15, "x.. ..x"],
  [16, "xx. .xx"],
  [17, "..x ..."],
  [18, "... x.."],
  [19, "xx. .xx"],
  [20, "x.. ..x"],
  [21, ".x. ..."],
];

// A web page keeps its own (Morning) colors whatever the app's theme is.
const PAGE_COLORS = tokensToCssVars("light") as CSSProperties;

/** The airline's seat page Scout is driving in the demo (W5.3); loaded only with `?demo=1`. */
export default function BrowserDemoPage() {
  return (
    <div className="sm-page" style={PAGE_COLORS} data-testid="browser-demo-page" aria-label="Choose your seat, airline.example.com">
      <div className="sm-main">
        <div className="sm-h">Choose your seat</div>
        <div className="sm-sub">Seattle (SEA) → Toronto (YYZ) · Fri, Jan 8 · 7:05 AM – 2:41 PM · Nonstop</div>
        <div className="sm-cols" aria-hidden="true">
          {"ABC DEF".split("").map((c, i) => (c === " " ? <span key={i} className="aisle" /> : <span key={i}>{c}</span>))}
        </div>
        <div className="sm-rows">
          {ROWS.map(([n, seats]) => (
            <div key={n} className="sm-row">
              <span className="sm-n">{n}</span>
              {seats.split("").map((s, i) =>
                s === " " ? (
                  <span key={i} className="aisle" />
                ) : (
                  <span key={i} className={s === "x" ? "sm-seat taken" : s === "S" ? "sm-seat mine" : "sm-seat"}>
                    {s === "S" && <i aria-hidden="true" />}
                  </span>
                ),
              )}
            </div>
          ))}
        </div>
      </div>
      <div className="sm-side">
        <div className="sm-box">
          <small>Your seat</small>
          <div className="sm-seatname">14C · Aisle</div>
          <small>Main cabin · no extra fee</small>
        </div>
        <div className="sm-box sm-fare">
          <div>
            <span>Fare</span>
            <b>$221.00</b>
          </div>
          <div>
            <span>Taxes &amp; fees</span>
            <b>$27.00</b>
          </div>
          <hr />
          <div>
            <span>Total</span>
            <b>$248.00 USD</b>
          </div>
        </div>
        <div className="sm-pay">Continue to payment</div>
      </div>
    </div>
  );
}
