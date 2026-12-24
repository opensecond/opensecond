// The socket to the server, as the rest of the worker uses it: whether it's ready (the server said hello) and how to
// tell the server something.

/** A message on the socket, either way. */
export interface Message {
  id?: unknown;
  method?: unknown;
  params?: unknown;
  [other: string]: unknown;
}

/** `message` serialized as JSON. */
export function serverJson(message: Message): string {
  return JSON.stringify(message);
}

/** One socket and what the back-off knows of it. */
export interface Link {
  ws: WebSocket;
  since: number;
  /** Pings unanswered in a row. */
  missed: number;
  /** The server answered a ping at least once. */
  answers: boolean;
  /** The server said hello: the profile is known. */
  ready: boolean;
  /** The server said this socket's pairing worked. */
  paired?: boolean;
}

let current: Link | null = null;

/** The socket now, if any. */
export function link(): Link | null {
  return current;
}

/** Makes `next` the socket. */
export function setLink(next: Link | null): void {
  current = next;
}

/** Whether the server knows this profile now. */
export function ready(): boolean {
  return current?.ready === true;
}

/** Tells the server `method` (when it's listening). */
export function emit(method: string, params: unknown): void {
  if (current?.ready) current.ws.send(serverJson({ method, params }));
}
