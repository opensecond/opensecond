export {};

declare global {
  /** Node 22 `@types/node` exposes `RequestInit` globally but omits the `BodyInit` alias. */
  type BodyInit = NonNullable<RequestInit["body"]>;
}
