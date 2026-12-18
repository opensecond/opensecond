import { useMemo } from "react";

export interface QrMatrixSvgProps {
  value: string;
  sizePx?: number;
  label?: string;
}

const MATRIX_SIZE = 21;

function isFinderCell(row: number, col: number): boolean | null {
  const corners = [
    [0, 0],
    [0, MATRIX_SIZE - 7],
    [MATRIX_SIZE - 7, 0],
  ];
  for (const [r0, c0] of corners) {
    if (r0 === undefined || c0 === undefined) continue;
    const dr = row - r0;
    const dc = col - c0;
    if (dr >= 0 && dr < 7 && dc >= 0 && dc < 7) {
      if (dr === 0 || dr === 6 || dc === 0 || dc === 6) return true;
      if (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4) return true;
      return false;
    }
    // 1px quiet separator around finder pattern
    if (dr >= -1 && dr <= 7 && dc >= -1 && dc <= 7) {
      return false;
    }
  }
  return null;
}

function buildMatrix(value: string): boolean[][] {
  const bytes = new TextEncoder().encode(value || "opensecond");
  let hash = 2166136261;
  for (const b of bytes) {
    hash ^= b;
    hash = Math.imul(hash, 16777619) >>> 0;
  }

  const grid: boolean[][] = [];
  let bitIdx = 0;
  for (let r = 0; r < MATRIX_SIZE; r += 1) {
    const row: boolean[] = [];
    for (let c = 0; c < MATRIX_SIZE; c += 1) {
      const finder = isFinderCell(r, c);
      if (finder !== null) {
        row.push(finder);
        continue;
      }
      if (r === 6 || c === 6) {
        row.push((r + c) % 2 === 0);
        continue;
      }
      const byte = bytes[bitIdx % bytes.length] ?? 0x5a;
      const maskBit = (hash >>> (bitIdx % 24)) & 1;
      const payloadBit = ((byte >>> (bitIdx % 8)) ^ maskBit ^ ((r * 3 + c) & 1)) & 1;
      row.push(payloadBit === 1);
      bitIdx += 1;
    }
    grid.push(row);
  }
  return grid;
}

/** Deterministic pure-TS SVG matrix code styled with semantic theme tokens (`--eh-bg` / `--eh-text`). */
export function QrMatrixSvg({ value, sizePx = 136, label = "Pairing QR code" }: QrMatrixSvgProps) {
  const matrix = useMemo(() => buildMatrix(value), [value]);

  return (
    <svg
      role="img"
      aria-label={label}
      data-testid="qr-matrix-svg"
      width={sizePx}
      height={sizePx}
      viewBox={`-2 -2 ${MATRIX_SIZE + 4} ${MATRIX_SIZE + 4}`}
      className="shrink-0 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)]"
    >
      <rect x={-2} y={-2} width={MATRIX_SIZE + 4} height={MATRIX_SIZE + 4} fill="var(--eh-bg)" />
      {matrix.map((row, r) =>
        row.map((filled, c) => (filled ? <rect key={`${r}-${c}`} x={c} y={r} width={1} height={1} fill="var(--eh-text)" /> : null)),
      )}
    </svg>
  );
}
