import { TEAMMATE_CAST, TEAMMATE_FACE_INK, TEAMMATE_FACE_SPARK, type TeammateRole } from "../theme/cast.ts";
import { cn } from "../utils/cn.ts";

/** What a teammate is doing, shown on its face: looking about, at work, waiting on you, pleased, or asleep. */
export type TeammateState = "idle" | "working" | "waiting" | "happy" | "resting";

export const TEAMMATE_STATES: readonly TeammateState[] = ["idle", "working", "waiting", "happy", "resting"];

/** The words that say what the face shows: a face is decoration, so its state is always in its name too. */
export const TEAMMATE_STATE_WORDS: Readonly<Record<TeammateState, string>> = {
  idle: "here",
  working: "working",
  waiting: "waiting for you",
  happy: "done",
  resting: "resting",
};

/** The drawing's frame: the head sits in a 128 by 110 box with room above it for dots, a question or sleep. */
export const TEAMMATE_VIEW_BOX = "-64 -72 128 110";
/** One crescent of the mark, drawn behind the disc; where it sits makes the character. */
export const TEAMMATE_CRESCENT_PATH = "M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z";

export interface TeammateAvatarProps {
  /** Which of the five it is: Lead (gold), Coder (sky), Scout (violet), Everyday (coral) or Guard (emerald). */
  role?: TeammateRole;
  state?: TeammateState;
  /** Width in px; the height follows the 128:110 drawing. */
  size?: number;
  /** The teammate's own name, for its label (the role's name when left out). */
  name?: string;
  /** Holds every face still. The system's reduced-motion setting and the app's own override already do. */
  reducedMotion?: boolean;
  /** Hides it from assistive tech when its name and state are already written next to it. */
  decorative?: boolean;
  className?: string;
  "data-testid"?: string;
}

function Eye({ x }: { x: number }) {
  return (
    <g className="eh-tm-lid">
      <ellipse cx={x} cy={-2} rx={5.2} ry={6.6} fill={TEAMMATE_FACE_INK} />
      <circle cx={x - 1.7} cy={-4.6} r={1.9} fill={TEAMMATE_FACE_SPARK} />
    </g>
  );
}

/**
 * A teammate from the cast: a small character cut from the OpenSecond mark, one disc and its crescents, with a face
 * that shows its live state. Plain SVG with no dependencies; it breathes, blinks and looks about, and every movement
 * stops under reduced motion.
 */
export function TeammateAvatar({
  role = "lead",
  state = "idle",
  size = 32,
  name,
  reducedMotion = false,
  decorative = false,
  className,
  "data-testid": testId,
}: TeammateAvatarProps) {
  const who = TEAMMATE_CAST[role];
  const label = `${name?.trim() || who.label}, ${TEAMMATE_STATE_WORDS[state]}`;
  const eyesOpen = state === "idle" || state === "working" || state === "waiting";
  const stroke = { fill: "none", stroke: TEAMMATE_FACE_INK, strokeWidth: 4.2, strokeLinecap: "round", strokeLinejoin: "round" } as const;

  return (
    <span
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative ? true : undefined}
      data-testid={testId}
      data-role={role}
      data-state={state}
      data-still={reducedMotion ? "true" : undefined}
      title={decorative ? undefined : label}
      style={{ width: `${size}px`, aspectRatio: "128 / 110" }}
      className={cn("eh-teammate relative inline-block shrink-0 select-none leading-none", className)}
    >
      <svg viewBox={TEAMMATE_VIEW_BOX} className="block h-full w-full overflow-visible" aria-hidden="true" focusable="false">
        <g className="eh-tm-body">
          <g transform={`translate(0 ${who.lift})`}>
            {who.parts.map((t) => (
              <path key={t} d={TEAMMATE_CRESCENT_PATH} transform={t} fill={who.deep} />
            ))}
            <circle r={35} fill={who.disc} />
            <path d={TEAMMATE_CRESCENT_PATH} transform="rotate(58) translate(-28)" fill={who.deep} opacity={0.32} />
            {eyesOpen && (
              <g className="eh-tm-gaze" data-part="eyes-open">
                <Eye x={-11.5} />
                <Eye x={11.5} />
              </g>
            )}
            {state === "happy" && <path data-part="eyes-happy" d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1" {...stroke} />}
            {state === "resting" && <path data-part="eyes-shut" d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2" {...stroke} />}
          </g>
        </g>
        {state === "working" && (
          <g data-part="thinking" fill={who.deep} className="eh-tm-dots">
            <circle cx={33} cy={-39} r={3} />
            <circle cx={42} cy={-48} r={4.4} />
            <circle cx={54} cy={-58} r={6} />
          </g>
        )}
        {state === "waiting" && (
          <g data-part="waiting">
            <circle cx={46} cy={-48} r={15} style={{ fill: `var(--eh-sun, ${TEAMMATE_CAST.lead.disc})` }} />
            <text
              x={46}
              y={-37}
              textAnchor="middle"
              fontSize={30}
              fontWeight={800}
              fill={TEAMMATE_FACE_INK}
              fontFamily="var(--eh-font-sans)"
            >
              ?
            </text>
          </g>
        )}
        {state === "resting" && (
          <g data-part="sleep" fill={who.deep} fontWeight={800} fontFamily="var(--eh-font-sans)">
            <text x={33} y={-36} fontSize={19}>
              z
            </text>
            <text x={46} y={-50} fontSize={26}>
              z
            </text>
          </g>
        )}
      </svg>
    </span>
  );
}
