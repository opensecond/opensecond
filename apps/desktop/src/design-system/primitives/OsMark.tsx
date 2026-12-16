/** The OpenSecond mark: a full disc and its crescent. */
export function OsMark({ size, className }: { size: number; className?: string }) {
  return (
    <svg viewBox="-54 -54 108 108" width={size} height={size} fill="currentColor" aria-hidden="true" className={className}>
      <circle cx="-14" r="35" />
      <path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z" />
    </svg>
  );
}
