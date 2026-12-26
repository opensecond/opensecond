// License: PolyForm-Noncommercial-1.0.0

import type { Pr5GlyphKind } from "@opensecond/client-sync/workItemPresentation";
import Svg, { Circle, Path } from "react-native-svg";
import { useTheme } from "@/theme";

/**
 * 16px/22px/28px PR 5 work-item status glyph matching Doop `pufMUVMvao`:
 * - `ok`: filled green circle + checkmark (proven)
 * - `bad`: filled red circle + X cross (failed CI)
 * - `hand`: filled grey circle + checkmark (closed by hand or before proof was saved)
 * - `go`: green ring + dot (agent working)
 * - `need`: solid amber dot (needs you)
 * - `ask`: ink circle + dot (lead must decide)
 * - `x`: grey crossed circle (cancelled)
 * - `q`: grey circle + question mark (unknown / no lead yet)
 * - `hollow`: dashed muted circle (not started or proof missing)
 */
export function WorkItemGlyph({ state, size = 16, hollowColor }: { state: Pr5GlyphKind; size?: number; hollowColor?: string }) {
  const { colors, warm } = useTheme();
  const okColor = warm.ringMoving ?? warm.okDot;
  const faintColor = colors.textTertiary;
  const offColor = hollowColor ?? colors.borderHeavy;
  const sunColor = warm.ringNeeds ?? warm.sun;

  return (
    <Svg width={size} height={size} viewBox="0 0 16 16" fill="none" testID={`work-item-glyph-${state}`}>
      {state === "ok" ? (
        <>
          <Circle cx="8" cy="8" r="7.5" fill={okColor} />
          <Path d="M4.8 8.3l2.2 2.2 4.3-4.7" stroke={colors.background} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : state === "bad" ? (
        <>
          <Circle cx="8" cy="8" r="7.5" fill={colors.danger} />
          <Path d="M5.4 5.4l5.2 5.2M10.6 5.4l-5.2 5.2" stroke={colors.background} strokeWidth="1.8" strokeLinecap="round" />
        </>
      ) : state === "go" ? (
        <>
          <Circle cx="8" cy="8" r="6.7" stroke={okColor} strokeWidth="1.6" strokeOpacity={0.45} />
          <Circle cx="8" cy="8" r="3.4" fill={okColor} />
        </>
      ) : state === "hand" ? (
        <>
          <Circle cx="8" cy="8" r="7.5" fill={faintColor} />
          <Path d="M4.8 8.3l2.2 2.2 4.3-4.7" stroke={colors.background} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : state === "x" ? (
        <>
          <Circle cx="8" cy="8" r="6.7" stroke={faintColor} strokeWidth="1.6" />
          <Path d="M3.5 12.5l9-9" stroke={faintColor} strokeWidth="1.6" />
        </>
      ) : state === "ask" ? (
        <>
          <Circle cx="8" cy="8" r="6.7" stroke={colors.text} strokeWidth="1.6" />
          <Circle cx="8" cy="8" r="1.8" fill={colors.text} />
        </>
      ) : state === "q" ? (
        <>
          <Circle cx="8" cy="8" r="6.7" stroke={faintColor} strokeWidth="1.6" />
          <Path
            d="M6.2 6.4a1.8 1.8 0 1 1 2.7 1.6c-.6.35-.9.6-.9 1.2M8 11.3v.01"
            stroke={faintColor}
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        </>
      ) : state === "need" ? (
        <Circle cx="8" cy="8" r="5" fill={sunColor} />
      ) : (
        <Circle cx="8" cy="8" r="6.7" stroke={offColor} strokeWidth="1.6" strokeDasharray="2.6 2.6" />
      )}
    </Svg>
  );
}
