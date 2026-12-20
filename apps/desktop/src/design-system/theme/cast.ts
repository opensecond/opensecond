/**
 * The cast: five teammates cut from the OpenSecond mark, one disc and its crescent. Where the crescent sits makes the
 * character; the colour says which one it is. The same drawings and colours as the website's cast, in every theme.
 */
export type TeammateRole = "lead" | "coder" | "scout" | "everyday" | "guard";

export interface TeammateCastMember {
  /** What the teammate is called when nobody has named it. */
  label: string;
  /** The disc. */
  disc: string;
  /** The crescent, and the marks it makes (thinking dots, a question, sleep). */
  deep: string;
  /** How far the head is lifted to stand on its feet. */
  lift: number;
  /** One transform per crescent, drawn behind the disc. */
  parts: readonly string[];
}

export const TEAMMATE_ROLES: readonly TeammateRole[] = ["lead", "coder", "scout", "everyday", "guard"];

export const TEAMMATE_CAST: Readonly<Record<TeammateRole, TeammateCastMember>> = {
  lead: { label: "Lead", disc: "#FFB84D", deep: "#F08A3C", lift: 0, parts: ["rotate(-6)"] },
  coder: {
    label: "Coder",
    disc: "#7CC4F8",
    deep: "#3F8FDB",
    lift: 0,
    parts: ["rotate(180) translate(8 0) scale(.72)", "translate(8 0) scale(.72)"],
  },
  scout: { label: "Scout", disc: "#B9A7F8", deep: "#7F69DE", lift: 0, parts: ["rotate(-78) translate(-4 0)"] },
  everyday: {
    label: "Everyday",
    disc: "#FF8D7A",
    deep: "#DD5A4C",
    lift: 0,
    parts: ["rotate(-132) translate(12 0) scale(.64)", "rotate(-48) translate(12 0) scale(.64)"],
  },
  guard: { label: "Guard", disc: "#7FD9AE", deep: "#36A97A", lift: -22, parts: ["rotate(90) translate(-6 0)"] },
};

/** The eyes and closed-eye strokes. */
export const TEAMMATE_FACE_INK = "#1B1410";
/** The glint in each eye. */
export const TEAMMATE_FACE_SPARK = "#FFFFFF";
