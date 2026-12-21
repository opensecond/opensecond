export type BotHairstyleRow = "tufts" | "haircuts" | "airy" | "nature" | "playful";

export type BotHairstyleCode =
  | "A1"
  | "A2"
  | "A3"
  | "A4"
  | "A5"
  | "B1"
  | "B2"
  | "B3"
  | "B4"
  | "B5"
  | "C1"
  | "C2"
  | "C3"
  | "C4"
  | "C5"
  | "D1"
  | "D2"
  | "D3"
  | "D4"
  | "D5"
  | "E1"
  | "E2"
  | "E3"
  | "E4"
  | "E5";

export interface BotHairstyle {
  readonly code: BotHairstyleCode;
  readonly slug: string;
  readonly name: string;
  readonly row: BotHairstyleRow;
  /** SVG path drawn behind the r=35 body disc in the native coordinate frame. */
  readonly path: string;
  /** Visual midpoint of the body disc union hair path, for centered square framing. */
  readonly center: Readonly<{ x: number; y: number }>;
}

export const BOT_HAIRSTYLE_CODES: readonly BotHairstyleCode[] = [
  "A1",
  "A2",
  "A3",
  "A4",
  "A5",
  "B1",
  "B2",
  "B3",
  "B4",
  "B5",
  "C1",
  "C2",
  "C3",
  "C4",
  "C5",
  "D1",
  "D2",
  "D3",
  "D4",
  "D5",
  "E1",
  "E2",
  "E3",
  "E4",
  "E5",
];

export const BOT_HAIRSTYLES: Readonly<Record<BotHairstyleCode, BotHairstyle>> = {
  A1: {
    code: "A1",
    slug: "bedhead",
    name: "Bedhead",
    row: "tufts",
    path: "M-11 -29 Q-23 -48 -10 -41 L-6 -38 C-10 -54 0 -55 2 -40 C14 -53 16 -44 8 -30Z",
    center: { x: 0, y: -7.8 },
  },
  A2: {
    code: "A2",
    slug: "swoop",
    name: "Swoop",
    row: "tufts",
    path: "M-15 -29 Q-18 -41 -4 -44 Q12 -46 16 -51 C20 -57 23 -39 8 -33 L2 -30Z",
    center: { x: 0, y: -8.6 },
  },
  A3: {
    code: "A3",
    slug: "curl",
    name: "Curl",
    row: "tufts",
    path: "M-5 -31 C-10 -40 -6 -54 6 -54 C19 -54 19 -38 8 -39 C3 -39 4 -45 8 -44 C13 -44 11 -50 5 -49 C-2 -48 -4 -40 2 -31Z",
    center: { x: 0, y: -9.5 },
  },
  A4: {
    code: "A4",
    slug: "part",
    name: "Part",
    row: "tufts",
    path: "M-5 -28 C-18 -33 -22 -47 -16 -47 C-8 -47 -3 -41 0 -37 C3 -41 10 -48 15 -46 C22 -43 10 -33 5 -30Z",
    center: { x: 0, y: -6 },
  },
  A5: {
    code: "A5",
    slug: "breeze",
    name: "Breeze",
    row: "tufts",
    path: "M-13 -27 C-9 -38 1 -51 18 -48 C23 -47 9 -44 8 -39 C18 -42 28 -41 24 -37 C19 -36 13 -34 11 -28 Z",
    center: { x: 0, y: -6.7 },
  },
  B1: {
    code: "B1",
    slug: "quiff",
    name: "Quiff",
    row: "haircuts",
    path: "M-22 -22 C-30 -33 -19 -47 -5 -46 C9 -45 13 -45 19 -49 C26 -53 25 -31 11 -26Z",
    center: { x: 0, y: -7.2 },
  },
  B2: {
    code: "B2",
    slug: "side-part",
    name: "Side part",
    row: "haircuts",
    path: "M-32 -6 Q-40 -27 -23 -37 Q-9 -46 8 -37 Q25 -42 31 -27 Q35 -21 32 -11 L10 -24 Z",
    center: { x: 0, y: -3.2 },
  },
  B3: {
    code: "B3",
    slug: "space-buns",
    name: "Space buns",
    row: "haircuts",
    path: "M-34 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0ZM12 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z",
    center: { x: 0, y: -3 },
  },
  B4: {
    code: "B4",
    slug: "cloud",
    name: "Cloud",
    row: "haircuts",
    path: "M-32 -9 C-39 -20 -34 -32 -24 -32 C-23 -43 -12 -46 -5 -42 C4 -53 20 -44 21 -36 C33 -36 39 -20 32 -9Z",
    center: { x: -0.1, y: -6.1 },
  },
  B5: {
    code: "B5",
    slug: "bob",
    name: "Bob",
    row: "haircuts",
    path: "M-29 16 C-46 20 -41 -23 -25 -33 C-12 -43 12 -43 25 -33 C41 -23 46 20 29 16 L20 -15 L-10 -20 Z",
    center: { x: 0, y: -2.7 },
  },
  C1: {
    code: "C1",
    slug: "three-rays",
    name: "Three rays",
    row: "airy",
    path: "M-3 -43 V-52 C-3 -56 3 -56 3 -52 V-43 C3 -39 -3 -39 -3 -43Z M15 -40 L19 -47 C21 -51 26 -48 24 -44 L20 -37 C18 -33 13 -36 15 -40Z M-15 -40 L-19 -47 C-21 -51 -26 -48 -24 -44 L-20 -37 C-18 -33 -13 -36 -15 -40 Z",
    center: { x: 0, y: -10 },
  },
  C2: {
    code: "C2",
    slug: "comb",
    name: "Comb",
    row: "airy",
    path: "M-16 -38 Q-6 -50 7 -49 Q10 -48 7 -46 L-5 -39 Z M0 -39 Q13 -47 22 -42 Q26 -40 21 -39 L9 -37Z",
    center: { x: 0, y: -7 },
  },
  C3: {
    code: "C3",
    slug: "twin-arcs",
    name: "Twin arcs",
    row: "airy",
    path: "M-33 -23 C-34 -36 -18 -48 -5 -40 Q-24 -36 -33 -23 Z M33 -23 C34 -36 18 -48 5 -40 Q24 -36 33 -23Z",
    center: { x: 0, y: -3.8 },
  },
  C4: {
    code: "C4",
    slug: "halo",
    name: "Halo",
    row: "airy",
    path: "M-22 -45 a22 6 0 1 0 44 0 a22 6 0 1 0 -44 0Z M-14 -45 a14 2 0 1 1 28 0 a14 2 0 1 1 -28 0Z",
    center: { x: 0, y: -8 },
  },
  C5: {
    code: "C5",
    slug: "wisp",
    name: "Wisp",
    row: "airy",
    path: "M-20 -35 C-7 -48 12 -53 27 -45 C34 -40 20 -44 13 -40 C26 -41 31 -36 31 -33 Q15 -41 -20 -35Z",
    center: { x: 0, y: -6.9 },
  },
  D1: {
    code: "D1",
    slug: "flame",
    name: "Flame",
    row: "nature",
    path: "M-12 -29 C-19 -43 -5 -43 -5 -53 Q-5 -57 0 -54 Q10 -49 9 -39 Q17 -46 16 -39 Q15 -33 9 -29Z",
    center: { x: 0, y: -10.1 },
  },
  D2: {
    code: "D2",
    slug: "fountain",
    name: "Fountain",
    row: "nature",
    path: "M0 -30 C-1 -42 5 -53 15 -50 C24 -46 15 -37 11 -43 C7 -44 4 -37 4 -29Z M0 -30 C1 -42 -5 -53 -15 -50 C-24 -46 -15 -37 -11 -43 C-7 -44 -4 -37 -4 -29 Z",
    center: { x: 0, y: -7.7 },
  },
  D3: {
    code: "D3",
    slug: "blossom",
    name: "Blossom",
    row: "nature",
    path: "M13.6 -41a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM20.6 -36a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM17.6 -28a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM9.6 -28a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM6.6 -36a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM15 -34a4 4 0 1 0 8 0a4 4 0 1 0 -8 0Z",
    center: { x: 0, y: -5.7 },
  },
  D4: {
    code: "D4",
    slug: "sprout",
    name: "Sprout",
    row: "nature",
    path: "M-2 -28 Q-1 -52 20 -52 C22 -41 13 -35 3 -35 L3 -27 Z M1 -30 Q-18 -30 -19 -45 Q-2 -46 1 -30Z",
    center: { x: 0, y: -8.5 },
  },
  D5: {
    code: "D5",
    slug: "feather",
    name: "Feather",
    row: "nature",
    path: "M-4 -28 C-4 -45 24 -54 28 -51 Q29 -46 19 -41 Q30 -42 25 -38 Q21 -33 4 -31Z",
    center: { x: 0, y: -8.3 },
  },
  E1: {
    code: "E1",
    slug: "crown",
    name: "Crown",
    row: "playful",
    path: "M-16 -29 L-21 -45 Q-22 -50 -17 -47 L-8 -41 L-2 -51 Q0 -54 2 -51 L9 -41 L18 -47 Q22 -49 21 -44 L16 -29Z",
    center: { x: 0, y: -8.7 },
  },
  E2: {
    code: "E2",
    slug: "top-knot",
    name: "Top knot",
    row: "playful",
    path: "M-11.5 -40a11.5 11.5 0 1 0 23 0a11.5 11.5 0 1 0 -23 0Z",
    center: { x: 0, y: -8.2 },
  },
  E3: {
    code: "E3",
    slug: "bow",
    name: "Bow",
    row: "playful",
    path: "M-4 -40 Q0 -43 4 -40 Q13 -50 18 -46 Q21 -41 18 -30 Q17 -27 4 -34 Q0 -31 -4 -34 Q-17 -27 -18 -30 Q-21 -41 -18 -46 Q-13 -50 -4 -40Z",
    center: { x: 0, y: -6.1 },
  },
  E4: {
    code: "E4",
    slug: "spark",
    name: "Spark",
    row: "playful",
    path: "M14 -33 Q24 -37 24 -48 Q25 -52 27 -48 Q29 -39 37 -38 Q42 -37 37 -35 Q29 -34 27 -25 Q26 -21 24 -25 Q22 -33 14 -33Z",
    center: { x: 2.3, y: -7.5 },
  },
  E5: {
    code: "E5",
    slug: "ponytail",
    name: "Ponytail",
    row: "playful",
    path: "M-5 -28 C-4 -46 18 -53 29 -40 C36 -32 35 -29 44 -27 C49 -24 31 -14 21 -26 Q15 -36 -5 -28Z",
    center: { x: 4.9, y: -5.8 },
  },
};

export const BOT_HAIRSTYLE_LIST: readonly BotHairstyle[] = BOT_HAIRSTYLE_CODES.map((code) => BOT_HAIRSTYLES[code]);
