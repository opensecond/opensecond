export type MathStyle = "italic" | "normal" | "bold" | "mono" | "symbol" | "op" | "rel" | "punct";

export type AccentKind = "hat" | "bar" | "overline" | "underline" | "vec" | "tilde" | "dot" | "ddot";

export type MathNode =
  | { kind: "text"; value: string; style: MathStyle }
  | { kind: "space"; width: number }
  | { kind: "row"; items: readonly MathNode[] }
  | { kind: "frac"; num: MathNode; den: MathNode; bar: boolean }
  | { kind: "sqrt"; body: MathNode; index?: MathNode }
  | { kind: "script"; base: MathNode; sup?: MathNode; sub?: MathNode }
  | { kind: "delim"; left: string; right: string; body: MathNode }
  | { kind: "bigop"; symbol: string; sub?: MathNode; sup?: MathNode; limitsAboveBelow: boolean }
  | { kind: "accent"; mark: AccentKind; body: MathNode }
  | { kind: "matrix"; rows: readonly (readonly MathNode[])[]; align: "center" | "left" };

export interface InlineMathRun {
  text: string;
  italic?: boolean;
  bold?: boolean;
  mono?: boolean;
}

type LexToken =
  | { type: "cmd"; name: string }
  | { type: "lbrace" }
  | { type: "rbrace" }
  | { type: "lbrack" }
  | { type: "rbrack" }
  | { type: "sup" }
  | { type: "sub" }
  | { type: "amp" }
  | { type: "ws" }
  | { type: "char"; value: string };

const MAX_TOKENS = 2000;
const MAX_DEPTH = 24;

const GREEK_ITALIC: Record<string, string> = {
  alpha: "α",
  beta: "β",
  gamma: "γ",
  delta: "δ",
  epsilon: "ϵ",
  varepsilon: "ε",
  zeta: "ζ",
  eta: "η",
  theta: "θ",
  vartheta: "ϑ",
  iota: "ι",
  kappa: "κ",
  lambda: "λ",
  mu: "μ",
  nu: "ν",
  xi: "ξ",
  pi: "π",
  varpi: "ϖ",
  rho: "ρ",
  varrho: "ϱ",
  sigma: "σ",
  varsigma: "ς",
  tau: "τ",
  upsilon: "υ",
  phi: "ϕ",
  varphi: "φ",
  chi: "χ",
  psi: "ψ",
  omega: "ω",
  ell: "ℓ",
  imath: "ı",
  jmath: "ȷ",
};

const GREEK_UPRIGHT: Record<string, string> = {
  Gamma: "Γ",
  Delta: "Δ",
  Theta: "Θ",
  Lambda: "Λ",
  Xi: "Ξ",
  Pi: "Π",
  Sigma: "Σ",
  Upsilon: "Υ",
  Phi: "Φ",
  Psi: "Ψ",
  Omega: "Ω",
  hbar: "ℏ",
  infty: "∞",
  partial: "∂",
  nabla: "∇",
  emptyset: "∅",
  varnothing: "∅",
  aleph: "ℵ",
  wp: "℘",
  Re: "ℜ",
  Im: "ℑ",
  forall: "∀",
  exists: "∃",
  nexists: "∄",
  neg: "¬",
  lnot: "¬",
  angle: "∠",
  measuredangle: "∡",
  perp: "⊥",
  parallel: "∥",
  top: "⊤",
  bot: "⊥",
  prime: "′",
  degree: "°",
  dots: "…",
  ldots: "…",
  cdots: "⋯",
  vdots: "⋮",
  ddots: "⋱",
  checkmark: "✓",
};

const BINARY_OPS: Record<string, string> = {
  cdot: "·",
  times: "×",
  div: "÷",
  pm: "±",
  mp: "∓",
  ast: "∗",
  star: "⋆",
  circ: "∘",
  bullet: "•",
  oplus: "⊕",
  ominus: "⊖",
  otimes: "⊗",
  oslash: "⊘",
  odot: "⊙",
  cup: "∪",
  cap: "∩",
  uplus: "⊎",
  sqcup: "⊔",
  sqcap: "⊓",
  vee: "∨",
  lor: "∨",
  wedge: "∧",
  land: "∧",
  setminus: "∖",
  smallsetminus: "∖",
  wr: "≀",
  dagger: "†",
  ddagger: "‡",
  amalg: "⨿",
  bmod: "mod",
};

const RELATIONS: Record<string, string> = {
  leq: "≤",
  le: "≤",
  geq: "≥",
  ge: "≥",
  neq: "≠",
  ne: "≠",
  equiv: "≡",
  approx: "≈",
  sim: "∼",
  simeq: "≃",
  cong: "≅",
  ncong: "≇",
  propto: "∝",
  ll: "≪",
  gg: "≫",
  prec: "≺",
  succ: "≻",
  preceq: "⪯",
  succeq: "⪰",
  in: "∈",
  notin: "∉",
  ni: "∋",
  subset: "⊂",
  subseteq: "⊆",
  nsubseteq: "⊈",
  supset: "⊃",
  supseteq: "⊇",
  nsupseteq: "⊉",
  sqsubset: "⊏",
  sqsubseteq: "⊑",
  sqsupset: "⊐",
  sqsupseteq: "⊒",
  vdash: "⊢",
  dashv: "⊣",
  models: "⊨",
  mid: "∣",
  nmid: "∤",
  therefore: "∴",
  because: "∵",
  to: "→",
  rightarrow: "→",
  gets: "←",
  leftarrow: "←",
  leftrightarrow: "↔",
  Rightarrow: "⇒",
  implies: "⇒",
  Leftarrow: "⇐",
  Leftrightarrow: "⇔",
  iff: "⇔",
  mapsto: "↦",
  hookrightarrow: "↪",
  hookleftarrow: "↩",
  uparrow: "↑",
  downarrow: "↓",
  updownarrow: "↕",
  nearrow: "↗",
  searrow: "↘",
  swarrow: "↙",
  nwarrow: "↖",
  coloneqq: "≔",
  eqqcolon: "≕",
};

const NAMED_FUNCTIONS = new Set([
  "sin",
  "cos",
  "tan",
  "cot",
  "sec",
  "csc",
  "arcsin",
  "arccos",
  "arctan",
  "sinh",
  "cosh",
  "tanh",
  "coth",
  "log",
  "ln",
  "exp",
  "arg",
  "det",
  "dim",
  "gcd",
  "hom",
  "ker",
  "lg",
  "Pr",
  "deg",
  "bmod",
]);

const BIG_OPERATORS: Record<string, { symbol: string; limitsAboveBelow: boolean }> = {
  sum: { symbol: "∑", limitsAboveBelow: true },
  prod: { symbol: "∏", limitsAboveBelow: true },
  coprod: { symbol: "∐", limitsAboveBelow: true },
  bigcup: { symbol: "⋃", limitsAboveBelow: true },
  bigcap: { symbol: "⋂", limitsAboveBelow: true },
  bigsqcup: { symbol: "⨆", limitsAboveBelow: true },
  bigoplus: { symbol: "⨁", limitsAboveBelow: true },
  bigotimes: { symbol: "⨂", limitsAboveBelow: true },
  bigvee: { symbol: "⋁", limitsAboveBelow: true },
  bigwedge: { symbol: "⋀", limitsAboveBelow: true },
  int: { symbol: "∫", limitsAboveBelow: false },
  iint: { symbol: "∬", limitsAboveBelow: false },
  iiint: { symbol: "∭", limitsAboveBelow: false },
  oint: { symbol: "∮", limitsAboveBelow: false },
  lim: { symbol: "lim", limitsAboveBelow: true },
  limsup: { symbol: "lim sup", limitsAboveBelow: true },
  liminf: { symbol: "lim inf", limitsAboveBelow: true },
  sup: { symbol: "sup", limitsAboveBelow: true },
  inf: { symbol: "inf", limitsAboveBelow: true },
  max: { symbol: "max", limitsAboveBelow: true },
  min: { symbol: "min", limitsAboveBelow: true },
  argmax: { symbol: "arg max", limitsAboveBelow: true },
  argmin: { symbol: "arg min", limitsAboveBelow: true },
};

const DELIM_MAP: Record<string, string> = {
  "(": "(",
  ")": ")",
  "[": "[",
  "]": "]",
  "{": "{",
  "}": "}",
  "|": "|",
  "‖": "‖",
  "/": "/",
  ".": "",
  backslash: "\\",
  lvert: "|",
  rvert: "|",
  lVert: "‖",
  rVert: "‖",
  langle: "⟨",
  rangle: "⟩",
  lfloor: "⌊",
  rfloor: "⌋",
  lceil: "⌈",
  rceil: "⌉",
};

const BLACKBOARD_MAP: Record<string, string> = {
  C: "ℂ",
  E: "𝔼",
  F: "𝔽",
  H: "ℍ",
  K: "𝕂",
  N: "ℕ",
  P: "ℙ",
  Q: "ℚ",
  R: "ℝ",
  Z: "ℤ",
  "1": "𝟙",
};

const SPACING_COMMANDS: Record<string, number> = {
  ",": 0.167,
  ":": 0.222,
  ";": 0.278,
  "!": -0.1,
  " ": 0.35,
  quad: 1.0,
  qquad: 2.0,
  thinspace: 0.167,
  medspace: 0.222,
  thickspace: 0.278,
  enspace: 0.5,
};

const ESCAPED_LITERALS: Record<string, string> = {
  "%": "%",
  $: "$",
  "{": "{",
  "}": "}",
  _: "_",
  "&": "&",
  "#": "#",
  "|": "‖",
};

const IGNORED_ZERO_ARG_COMMANDS = new Set([
  "displaystyle",
  "textstyle",
  "scriptstyle",
  "scriptscriptstyle",
  "limits",
  "nolimits",
  "big",
  "Big",
  "bigg",
  "Bigg",
  "bigl",
  "Bigl",
  "biggl",
  "Biggl",
  "bigr",
  "Bigr",
  "biggr",
  "Biggr",
  "bigm",
  "Bigm",
  "biggm",
  "Biggm",
  "relax",
  "nonumber",
  "notag",
]);

const TEXT_MODE_COMMANDS = new Set(["text", "textrm", "textup", "mathrm", "operatorname", "mbox"]);
const BOLD_COMMANDS = new Set(["mathbf", "textbf", "boldsymbol", "bm"]);
const MONO_COMMANDS = new Set(["mathtt", "texttt"]);
const ITALIC_COMMANDS = new Set(["mathit", "textit", "emph"]);
const UPRIGHT_FONT_COMMANDS = new Set(["mathsf", "textsf", "mathcal", "mathscr", "mathfrak"]);

const ACCENT_COMMANDS: Record<string, AccentKind> = {
  hat: "hat",
  widehat: "hat",
  bar: "bar",
  overline: "overline",
  underline: "underline",
  vec: "vec",
  tilde: "tilde",
  widetilde: "tilde",
  dot: "dot",
  ddot: "ddot",
};

const UNSAFE_SKIP_BODY_COMMANDS = new Set(["url", "includegraphics", "def", "gdef", "newcommand", "renewcommand", "let"]);
const UNSAFE_UNWRAP_SECOND_COMMANDS = new Set(["href", "htmlData", "htmlStyle", "htmlClass", "htmlId", "color", "textcolor", "fcolorbox"]);

const NOT_NEGATIONS: Record<string, string> = {
  "=": "≠",
  "<": "≮",
  ">": "≯",
  "∈": "∉",
  "≡": "≢",
  "⊂": "⊄",
  "⊆": "⊈",
  "⊃": "⊅",
  "⊇": "⊉",
  "∼": "≁",
};

const SUPERSCRIPT_MAP: Record<string, string> = {
  "0": "⁰",
  "1": "¹",
  "2": "²",
  "3": "³",
  "4": "⁴",
  "5": "⁵",
  "6": "⁶",
  "7": "⁷",
  "8": "⁸",
  "9": "⁹",
  "+": "⁺",
  "-": "⁻",
  "−": "⁻",
  "=": "⁼",
  "(": "⁽",
  ")": "⁾",
  n: "ⁿ",
  i: "ⁱ",
};

const SUBSCRIPT_MAP: Record<string, string> = {
  "0": "₀",
  "1": "₁",
  "2": "₂",
  "3": "₃",
  "4": "₄",
  "5": "₅",
  "6": "₆",
  "7": "₇",
  "8": "₈",
  "9": "₉",
  "+": "₊",
  "-": "₋",
  "−": "₋",
  "=": "₌",
  "(": "₍",
  ")": "₎",
  a: "ₐ",
  e: "ₑ",
  h: "ₕ",
  i: "ᵢ",
  j: "ⱼ",
  k: "ₖ",
  l: "ₗ",
  m: "ₘ",
  n: "ₙ",
  o: "ₒ",
  p: "ₚ",
  r: "ᵣ",
  s: "ₛ",
  t: "ₜ",
  u: "ᵤ",
  v: "ᵥ",
  x: "ₓ",
};

const MATRIX_DELIMS: Record<string, readonly [string, string, "center" | "left"]> = {
  matrix: ["", "", "center"],
  smallmatrix: ["", "", "center"],
  pmatrix: ["(", ")", "center"],
  bmatrix: ["[", "]", "center"],
  Bmatrix: ["{", "}", "center"],
  vmatrix: ["|", "|", "center"],
  Vmatrix: ["‖", "‖", "center"],
  cases: ["{", "", "left"],
  aligned: ["", "", "left"],
  align: ["", "", "left"],
  "align*": ["", "", "left"],
  gathered: ["", "", "center"],
  array: ["", "", "center"],
};

function tokenizeLatex(src: string): LexToken[] {
  const tokens: LexToken[] = [];
  let i = 0;
  while (i < src.length && tokens.length < MAX_TOKENS) {
    const ch = src[i]!;
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      while (i < src.length && (src[i] === " " || src[i] === "\t" || src[i] === "\n" || src[i] === "\r")) {
        i += 1;
      }
      tokens.push({ type: "ws" });
      continue;
    }
    if (ch === "\\") {
      const next = src[i + 1];
      if (next === undefined) {
        i += 1;
        continue;
      }
      if (next === "\\") {
        tokens.push({ type: "cmd", name: "\\\\" });
        i += 2;
        continue;
      }
      if (/[A-Za-z]/.test(next)) {
        let end = i + 1;
        while (end < src.length && /[A-Za-z*]/.test(src[end]!)) {
          end += 1;
        }
        tokens.push({ type: "cmd", name: src.slice(i + 1, end) });
        i = end;
        continue;
      }
      tokens.push({ type: "cmd", name: next });
      i += 2;
      continue;
    }
    if (ch === "{") tokens.push({ type: "lbrace" });
    else if (ch === "}") tokens.push({ type: "rbrace" });
    else if (ch === "[") tokens.push({ type: "lbrack" });
    else if (ch === "]") tokens.push({ type: "rbrack" });
    else if (ch === "^") tokens.push({ type: "sup" });
    else if (ch === "_") tokens.push({ type: "sub" });
    else if (ch === "&") tokens.push({ type: "amp" });
    else tokens.push({ type: "char", value: ch });
    i += 1;
  }
  return tokens;
}

class LatexParser {
  private readonly tokens: readonly LexToken[];
  private pos = 0;
  private depth = 0;

  constructor(tokens: readonly LexToken[]) {
    this.tokens = tokens;
  }

  private peek(preserveWs = false): LexToken | undefined {
    if (!preserveWs) {
      while (this.tokens[this.pos]?.type === "ws") {
        this.pos += 1;
      }
    }
    return this.tokens[this.pos];
  }

  private consume(preserveWs = false): LexToken | undefined {
    const tok = this.peek(preserveWs);
    if (tok) this.pos += 1;
    return tok;
  }

  private parseBraceText(): string {
    const first = this.peek();
    if (first?.type !== "lbrace") {
      const single = this.consume();
      if (!single) return "";
      if (single.type === "char") return single.value;
      if (single.type === "cmd") return single.name;
      return "";
    }
    this.consume();
    let depth = 1;
    let out = "";
    while (this.pos < this.tokens.length && depth > 0) {
      const tok = this.tokens[this.pos++]!;
      if (tok.type === "lbrace") {
        depth += 1;
        out += "{";
      } else if (tok.type === "rbrace") {
        depth -= 1;
        if (depth > 0) out += "}";
      } else if (tok.type === "ws") {
        out += " ";
      } else if (tok.type === "char") {
        out += tok.value;
      } else if (tok.type === "cmd") {
        out += ESCAPED_LITERALS[tok.name] ?? `\\${tok.name}`;
      } else if (tok.type === "lbrack") out += "[";
      else if (tok.type === "rbrack") out += "]";
    }
    return out;
  }

  private skipOptionalBracketArg(): MathNode | undefined {
    if (this.peek()?.type !== "lbrack") return undefined;
    this.consume();
    const items: MathNode[] = [];
    let nested = 0;
    while (this.pos < this.tokens.length) {
      const tok = this.peek()!;
      if (tok.type === "rbrack" && nested === 0) {
        this.consume();
        break;
      }
      if (tok.type === "lbrack") {
        nested += 1;
      } else if (tok.type === "rbrack") {
        nested -= 1;
      }
      items.push(this.parseScriptedAtom(false));
    }
    return compactRow(items);
  }

  private readDelimiterToken(): string {
    const tok = this.consume();
    if (!tok) return "";
    if (tok.type === "char") return DELIM_MAP[tok.value] ?? tok.value;
    if (tok.type === "lbrack") return "[";
    if (tok.type === "rbrack") return "]";
    if (tok.type === "cmd") return DELIM_MAP[tok.name] ?? "";
    return "";
  }

  parseSequence(stopOn?: "rbrace" | "right" | "matrix" | "endEnv", preserveWs = false): MathNode {
    if (this.depth >= MAX_DEPTH) {
      this.pos = this.tokens.length;
      return { kind: "row", items: [] };
    }
    this.depth += 1;
    const items: MathNode[] = [];
    while (true) {
      const tok = this.peek(preserveWs);
      if (!tok) break;
      if (stopOn === "rbrace" && tok.type === "rbrace") {
        this.consume(preserveWs);
        break;
      }
      if (stopOn === "right" && tok.type === "cmd" && tok.name === "right") {
        break;
      }
      if (stopOn === "matrix" && (tok.type === "amp" || (tok.type === "cmd" && (tok.name === "\\\\" || tok.name === "end")))) {
        break;
      }
      if (stopOn === "endEnv" && tok.type === "cmd" && tok.name === "end") {
        break;
      }
      if (tok.type === "ws") {
        this.consume(true);
        items.push({ kind: "text", value: " ", style: "normal" });
        continue;
      }
      if (tok.type === "rbrace") {
        this.consume(preserveWs);
        continue;
      }
      items.push(this.parseScriptedAtom(preserveWs));
    }
    this.depth -= 1;
    return compactRow(items);
  }

  private parseScriptedAtom(preserveWs: boolean): MathNode {
    const base = this.parseAtom(preserveWs);
    let sup: MathNode | undefined;
    let sub: MathNode | undefined;
    let limitsOverride: boolean | undefined;

    while (true) {
      const next = this.peek(false);
      if (!next) break;
      if (next.type === "cmd" && (next.name === "limits" || next.name === "nolimits")) {
        this.consume();
        limitsOverride = next.name === "limits";
        continue;
      }
      if (next.type === "sup" && sup === undefined) {
        this.consume();
        sup = this.parseAtom(false);
        continue;
      }
      if (next.type === "sub" && sub === undefined) {
        this.consume();
        sub = this.parseAtom(false);
        continue;
      }
      break;
    }

    if (base.kind === "bigop") {
      return {
        ...base,
        ...(sub ? { sub } : {}),
        ...(sup ? { sup } : {}),
        limitsAboveBelow: limitsOverride ?? base.limitsAboveBelow,
      };
    }

    if (!sup && !sub) return base;
    return {
      kind: "script",
      base,
      ...(sup ? { sup } : {}),
      ...(sub ? { sub } : {}),
    };
  }

  private parseAtom(preserveWs: boolean): MathNode {
    const tok = this.consume(preserveWs);
    if (!tok) return { kind: "row", items: [] };

    if (tok.type === "lbrace") {
      return this.parseSequence("rbrace", preserveWs);
    }
    if (tok.type === "rbrace") {
      return { kind: "row", items: [] };
    }
    if (tok.type === "lbrack") {
      return { kind: "text", value: "[", style: "punct" };
    }
    if (tok.type === "rbrack") {
      return { kind: "text", value: "]", style: "punct" };
    }
    if (tok.type === "sup" || tok.type === "sub") {
      return { kind: "row", items: [] };
    }
    if (tok.type === "amp") {
      return { kind: "space", width: 0.4 };
    }
    if (tok.type === "ws") {
      return { kind: "text", value: " ", style: "normal" };
    }
    if (tok.type === "char") {
      return classifyChar(tok.value, preserveWs);
    }

    return this.parseCommand(tok.name);
  }

  private parseStyledArg(style: "normal" | "bold" | "mono" | "italic", preserveTextWs: boolean): MathNode {
    if (this.peek()?.type !== "lbrace") {
      const atom = this.parseAtom(preserveTextWs);
      return restyleNode(atom, style);
    }
    this.consume();
    const inner = this.parseSequence("rbrace", preserveTextWs);
    return restyleNode(inner, style);
  }

  private parseCommand(name: string): MathNode {
    if (IGNORED_ZERO_ARG_COMMANDS.has(name)) {
      return { kind: "row", items: [] };
    }
    if (name === "\\\\") {
      return { kind: "space", width: 0.6 };
    }
    if (name in SPACING_COMMANDS) {
      return { kind: "space", width: SPACING_COMMANDS[name]! };
    }
    if (name in ESCAPED_LITERALS) {
      return { kind: "text", value: ESCAPED_LITERALS[name]!, style: "normal" };
    }
    if (name in GREEK_ITALIC) {
      return { kind: "text", value: GREEK_ITALIC[name]!, style: "italic" };
    }
    if (name in GREEK_UPRIGHT) {
      return { kind: "text", value: GREEK_UPRIGHT[name]!, style: "symbol" };
    }
    if (name in BINARY_OPS) {
      return { kind: "text", value: BINARY_OPS[name]!, style: "op" };
    }
    if (name in RELATIONS) {
      return { kind: "text", value: RELATIONS[name]!, style: "rel" };
    }
    if (name in BIG_OPERATORS) {
      const info = BIG_OPERATORS[name]!;
      return { kind: "bigop", symbol: info.symbol, limitsAboveBelow: info.limitsAboveBelow };
    }
    if (NAMED_FUNCTIONS.has(name)) {
      return { kind: "text", value: name, style: "normal" };
    }
    if (name === "pmod" || name === "pod") {
      const arg = this.parseAtom(false);
      return compactRow([
        { kind: "space", width: 0.35 },
        { kind: "text", value: "(mod ", style: "normal" },
        arg,
        { kind: "text", value: ")", style: "normal" },
      ]);
    }
    if (name === "frac" || name === "dfrac" || name === "tfrac" || name === "cfrac") {
      const num = this.parseAtom(false);
      const den = this.parseAtom(false);
      return { kind: "frac", num, den, bar: true };
    }
    if (name === "binom" || name === "dbinom" || name === "tbinom") {
      const num = this.parseAtom(false);
      const den = this.parseAtom(false);
      return { kind: "delim", left: "(", right: ")", body: { kind: "frac", num, den, bar: false } };
    }
    if (name === "sqrt") {
      const index = this.skipOptionalBracketArg();
      const body = this.parseAtom(false);
      return { kind: "sqrt", body, ...(index ? { index } : {}) };
    }
    if (name === "left") {
      const left = this.readDelimiterToken();
      const body = this.parseSequence("right", false);
      let right = "";
      if (this.peek()?.type === "cmd" && (this.peek() as { name: string }).name === "right") {
        this.consume();
        right = this.readDelimiterToken();
      }
      return { kind: "delim", left, right, body };
    }
    if (name === "right") {
      this.readDelimiterToken();
      return { kind: "row", items: [] };
    }
    if (name === "not") {
      const next = this.parseAtom(false);
      if (next.kind === "text" && next.value in NOT_NEGATIONS) {
        return { kind: "text", value: NOT_NEGATIONS[next.value]!, style: "rel" };
      }
      return next;
    }
    if (name === "mathbb") {
      const raw = this.parseBraceText();
      const mapped = Array.from(raw)
        .map((ch) => BLACKBOARD_MAP[ch] ?? ch)
        .join("");
      return { kind: "text", value: mapped, style: "normal" };
    }
    if (TEXT_MODE_COMMANDS.has(name)) {
      return this.parseStyledArg("normal", true);
    }
    if (BOLD_COMMANDS.has(name)) {
      return this.parseStyledArg("bold", name === "textbf");
    }
    if (MONO_COMMANDS.has(name)) {
      return this.parseStyledArg("mono", name === "texttt");
    }
    if (ITALIC_COMMANDS.has(name)) {
      return this.parseStyledArg("italic", name === "textit");
    }
    if (UPRIGHT_FONT_COMMANDS.has(name)) {
      return this.parseStyledArg("normal", false);
    }
    if (name in ACCENT_COMMANDS) {
      const body = this.parseAtom(false);
      return { kind: "accent", mark: ACCENT_COMMANDS[name]!, body };
    }
    if (name === "xrightarrow" || name === "xleftarrow") {
      this.skipOptionalBracketArg();
      const label = this.parseAtom(false);
      const arrow: MathNode = { kind: "text", value: name === "xrightarrow" ? "→" : "←", style: "rel" };
      return { kind: "script", base: arrow, sup: label };
    }
    if (name === "boxed") {
      const inner = this.parseAtom(false);
      return { kind: "delim", left: "[", right: "]", body: inner };
    }
    if (name === "begin") {
      return this.parseEnvironment();
    }
    if (name === "end") {
      this.parseBraceText();
      return { kind: "row", items: [] };
    }
    if (UNSAFE_SKIP_BODY_COMMANDS.has(name)) {
      this.skipOptionalBracketArg();
      this.parseBraceText();
      return { kind: "row", items: [] };
    }
    if (UNSAFE_UNWRAP_SECOND_COMMANDS.has(name)) {
      this.skipOptionalBracketArg();
      this.parseBraceText();
      if (name === "fcolorbox") this.parseBraceText();
      return this.parseAtom(false);
    }
    if (name === "cancel" || name === "bcancel" || name === "xcancel" || name === "phantom" || name === "hphantom" || name === "vphantom") {
      const inner = this.parseAtom(false);
      return name.includes("phantom") ? { kind: "row", items: [] } : inner;
    }

    // Fallback for unknown commands: strip backslash only or display readable command name safely
    return { kind: "text", value: `\\${name}`, style: "mono" };
  }

  private parseEnvironment(): MathNode {
    const envName = this.parseBraceText().trim();
    if (envName === "array") {
      this.skipOptionalBracketArg();
      this.parseBraceText();
    }
    const spec = MATRIX_DELIMS[envName] ?? ["", "", "center"];
    const rows: MathNode[][] = [];
    let currentRow: MathNode[] = [];

    while (this.pos < this.tokens.length) {
      const tok = this.peek();
      if (!tok) break;
      if (tok.type === "cmd" && tok.name === "end") {
        this.consume();
        this.parseBraceText();
        break;
      }
      const cell = this.parseSequence("matrix", false);
      currentRow.push(cell);
      const sep = this.peek();
      if (sep?.type === "amp") {
        this.consume();
      } else if (sep?.type === "cmd" && sep.name === "\\\\") {
        this.consume();
        this.skipOptionalBracketArg();
        rows.push(currentRow);
        currentRow = [];
      }
    }

    if (currentRow.length > 0 && currentRow.some((cell) => cell.kind !== "row" || cell.items.length > 0)) {
      rows.push(currentRow);
    }

    const matrixNode: MathNode = { kind: "matrix", rows, align: spec[2] };
    if (spec[0] || spec[1]) {
      return { kind: "delim", left: spec[0], right: spec[1], body: matrixNode };
    }
    return matrixNode;
  }
}

function classifyChar(ch: string, preserveWs: boolean): MathNode {
  if (preserveWs) {
    return { kind: "text", value: ch, style: "normal" };
  }
  if (/[A-Za-z]/.test(ch)) {
    return { kind: "text", value: ch, style: "italic" };
  }
  if (/[0-9.]/.test(ch)) {
    return { kind: "text", value: ch, style: "normal" };
  }
  if (ch === "-") {
    return { kind: "text", value: "−", style: "op" };
  }
  if (ch === "+" || ch === "*" || ch === "/") {
    return { kind: "text", value: ch, style: "op" };
  }
  if (ch === "=" || ch === "<" || ch === ">" || ch === "~") {
    return { kind: "text", value: ch, style: "rel" };
  }
  if (ch === "(" || ch === ")" || ch === "," || ch === ";" || ch === ":" || ch === "!" || ch === "'" || ch === "|") {
    return { kind: "text", value: ch, style: "punct" };
  }
  return { kind: "text", value: ch, style: "normal" };
}

function restyleNode(node: MathNode, target: "normal" | "bold" | "mono" | "italic"): MathNode {
  switch (node.kind) {
    case "text":
      return { ...node, style: target };
    case "row":
      return { kind: "row", items: node.items.map((item) => restyleNode(item, target)) };
    case "script":
      return {
        ...node,
        base: restyleNode(node.base, target),
      };
    case "delim":
      return { ...node, body: restyleNode(node.body, target) };
    default:
      return node;
  }
}

const MERGEABLE_TEXT_STYLES = new Set<MathStyle>(["normal", "italic", "bold", "mono"]);

function compactRow(items: MathNode[]): MathNode {
  const flat: MathNode[] = [];
  for (const item of items) {
    const expanded = item.kind === "row" ? item.items : [item];
    for (const node of expanded) {
      const prev = flat.at(-1);
      if (prev && prev.kind === "text" && node.kind === "text" && prev.style === node.style && MERGEABLE_TEXT_STYLES.has(prev.style)) {
        flat[flat.length - 1] = { kind: "text", value: prev.value + node.value, style: prev.style };
      } else {
        flat.push(node);
      }
    }
  }
  if (flat.length === 1) return flat[0]!;
  return { kind: "row", items: flat };
}

/** Parses LaTeX math source into a bounded AST. Never throws on malformed or truncated input. */
export function parseLatex(latex: string): MathNode {
  const tokens = tokenizeLatex(latex);
  const parser = new LatexParser(tokens);
  return parser.parseSequence(undefined, false);
}

function mergeInlineRuns(runs: InlineMathRun[]): InlineMathRun[] {
  const merged: InlineMathRun[] = [];
  for (const r of runs) {
    if (r.text === "") continue;
    const prev = merged.at(-1);
    if (
      prev &&
      Boolean(prev.italic) === Boolean(r.italic) &&
      Boolean(prev.bold) === Boolean(r.bold) &&
      Boolean(prev.mono) === Boolean(r.mono)
    ) {
      prev.text += r.text;
    } else {
      merged.push({ ...r });
    }
  }
  return merged;
}

function extractPlainRuns(
  node: MathNode,
  out: InlineMathRun[],
  prevKind: "start" | "op" | "rel" | "punct" | "atom",
): "start" | "op" | "rel" | "punct" | "atom" {
  switch (node.kind) {
    case "text": {
      if (node.style === "rel") {
        if (prevKind !== "start") out.push({ text: " " });
        out.push({ text: node.value });
        out.push({ text: " " });
        return "rel";
      }
      if (node.style === "op") {
        const isUnaryMinus = node.value === "−" && (prevKind === "start" || prevKind === "rel" || prevKind === "op");
        if (isUnaryMinus) {
          out.push({ text: "−" });
          return "op";
        }
        if (prevKind !== "start") out.push({ text: " " });
        out.push({ text: node.value });
        out.push({ text: " " });
        return "op";
      }
      if (node.style === "punct") {
        out.push({ text: node.value });
        if (node.value === "," || node.value === ";") {
          out.push({ text: " " });
          return "punct";
        }
        return node.value === "(" ? "start" : "atom";
      }
      out.push({
        text: node.value,
        ...(node.style === "italic" ? { italic: true } : {}),
        ...(node.style === "bold" ? { bold: true } : {}),
        ...(node.style === "mono" ? { mono: true } : {}),
      });
      return "atom";
    }
    case "space":
      if (node.width > 0.1) out.push({ text: " " });
      return prevKind;
    case "row": {
      let cur = prevKind;
      for (const item of node.items) {
        cur = extractPlainRuns(item, out, cur);
      }
      return cur;
    }
    case "frac": {
      const numStr = formatNodePlainText(node.num).trim();
      const denStr = formatNodePlainText(node.den).trim();
      if (!node.bar) {
        out.push({ text: `C(${numStr}, ${denStr})` });
        return "atom";
      }
      const supNum = mapChars(numStr, SUPERSCRIPT_MAP);
      const subDen = mapChars(denStr, SUBSCRIPT_MAP);
      if (supNum !== null && subDen !== null && numStr.length <= 4 && denStr.length <= 4) {
        out.push({ text: `${supNum}⁄${subDen}` });
        return "atom";
      }
      const numRuns = nodeToRuns(node.num);
      const denRuns = nodeToRuns(node.den);
      const wrapNum = needsFractionParens(numStr);
      const wrapDen = needsFractionParens(denStr);
      if (wrapNum) out.push({ text: "(" });
      out.push(...numRuns);
      if (wrapNum) out.push({ text: ")" });
      out.push({ text: "/" });
      if (wrapDen) out.push({ text: "(" });
      out.push(...denRuns);
      if (wrapDen) out.push({ text: ")" });
      return "atom";
    }
    case "sqrt": {
      const indexStr = node.index ? formatNodePlainText(node.index).trim() : "";
      const bodyStr = formatNodePlainText(node.body).trim();
      const prefix =
        indexStr === "3" ? "∛" : indexStr === "4" ? "∜" : indexStr ? `${mapChars(indexStr, SUPERSCRIPT_MAP) ?? indexStr}√` : "√";
      out.push({ text: prefix });
      const compound = bodyStr.length > 1 && /[+\-−*/\s]/.test(bodyStr);
      if (compound) out.push({ text: "(" });
      out.push(...nodeToRuns(node.body));
      if (compound) out.push({ text: ")" });
      return "atom";
    }
    case "script": {
      extractPlainRuns(node.base, out, prevKind);
      if (node.sub) {
        const subText = formatNodePlainText(node.sub).trim();
        const uni = mapChars(subText, SUBSCRIPT_MAP);
        if (uni !== null) {
          out.push({ text: uni });
        } else {
          out.push({ text: subText.length > 1 ? `_(${subText})` : `_${subText}` });
        }
      }
      if (node.sup) {
        const supText = formatNodePlainText(node.sup).trim();
        const uni = mapChars(supText, SUPERSCRIPT_MAP);
        if (uni !== null) {
          out.push({ text: uni });
        } else {
          out.push({ text: supText.length > 1 ? `^(${supText})` : `^${supText}` });
        }
      }
      return "atom";
    }
    case "delim": {
      if (node.left) out.push({ text: node.left });
      extractPlainRuns(node.body, out, "start");
      if (node.right) out.push({ text: node.right });
      return "atom";
    }
    case "bigop": {
      out.push({ text: node.symbol });
      if (node.sub) {
        const subText = formatNodePlainText(node.sub).trim();
        const uni = mapChars(subText, SUBSCRIPT_MAP);
        out.push({ text: uni ?? `_(${subText})` });
      }
      if (node.sup) {
        const supText = formatNodePlainText(node.sup).trim();
        const uni = mapChars(supText, SUPERSCRIPT_MAP);
        out.push({ text: uni ?? `^(${supText})` });
      }
      out.push({ text: " " });
      return "atom";
    }
    case "accent": {
      out.push(...nodeToRuns(node.body));
      const suffix: Record<AccentKind, string> = {
        hat: "\u0302",
        bar: "\u0304",
        overline: "\u0304",
        underline: "\u0332",
        vec: "\u20D7",
        tilde: "\u0303",
        dot: "\u0307",
        ddot: "\u0308",
      };
      out.push({ text: suffix[node.mark] });
      return "atom";
    }
    case "matrix": {
      const rowTexts = node.rows.map((r) => r.map((c) => formatNodePlainText(c).trim()).join(", "));
      out.push({ text: rowTexts.join("; ") });
      return "atom";
    }
  }
}

function mapChars(text: string, table: Record<string, string>): string | null {
  if (text.length === 0) return null;
  let out = "";
  for (const ch of text) {
    const mapped = table[ch];
    if (mapped === undefined) return null;
    out += mapped;
  }
  return out;
}

function needsFractionParens(text: string): boolean {
  return text.length > 1 && /[+\-−×·÷\s]/.test(text);
}

function nodeToRuns(node: MathNode): InlineMathRun[] {
  const runs: InlineMathRun[] = [];
  extractPlainRuns(node, runs, "start");
  return runs;
}

function formatNodePlainText(node: MathNode): string {
  return nodeToRuns(node)
    .map((r) => r.text)
    .join("");
}

/** Formats LaTeX inline math into clean styled typographic runs (italic variables, Unicode fractions/scripts). */
export function formatInlineMathRuns(latex: string): InlineMathRun[] {
  const ast = parseLatex(latex);
  const runs: InlineMathRun[] = [];
  extractPlainRuns(ast, runs, "start");
  return mergeInlineRuns(runs);
}

/** Plain readable Unicode representation of inline or display LaTeX math (for accessibility labels and previews). */
export function formatInlineMathText(latex: string): string {
  return formatInlineMathRuns(latex)
    .map((r) => r.text)
    .join("")
    .replace(/\s+/g, " ")
    .trim();
}
