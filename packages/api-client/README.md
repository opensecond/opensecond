# @opensecond/api-client

The TypeScript client for the OpenSecond API, used by the mobile and web apps. Placeholder: it
arrives after the server's first slice.

> **Status:** Active TypeScript clients currently use `@opensecond/api-types` (generated OpenAPI
> wire schemas, drift-checked in CI) and `@opensecond/client-api` (shared HTTP, SSE, and chunked
> upload transport). `packages/api-client` remains reserved for future OpenAPI client generation.

It will be generated, never edited: `openapi-typescript` builds the types from
`crates/opensecond-server/openapi.json` (the document the Rust server produces), and `openapi-fetch`
is the runtime. A CI job will regenerate it and fail if the committed client differs. See
[docs/architecture.md](../../docs/architecture.md).
