<p align="center">
  <img src="assets/brand/opensecond-lockup-on-light.svg#gh-light-mode-only" alt="OpenSecond" width="360">
  <img src="assets/brand/opensecond-lockup-on-dark.svg#gh-dark-mode-only" alt="OpenSecond" width="360">
</p>

# OpenSecond

[![status: alpha](https://img.shields.io/badge/status-alpha-b83d0c)](#status)

**OpenSecond** is an open-source personal assistant you run yourself: a desktop app, **OpenSecond**
(Electron + React/TypeScript in `apps/desktop`), and the server it talks to, written in Rust. Website: [opensecond.ai](https://opensecond.ai).

## Status

**Alpha**: early and changing fast; expect rough edges. Your data stays on your own hut. What works today
and what's coming is in [Getting started](https://opensecond.ai/docs/getting-started/). Downloads are on
[GitHub Releases](https://github.com/opensecond/opensecond/releases) and
[opensecond.ai/download](https://opensecond.ai/download/). Report issues in
[GitHub Issues](https://github.com/opensecond/opensecond/issues); security issues as [SECURITY.md](SECURITY.md) says.

## Docs

The docs are at [opensecond.ai/docs](https://opensecond.ai/docs/), built from [`docs/`](docs/README.md) in this
repository:

- [Getting started](https://opensecond.ai/docs/getting-started/), [Install](https://opensecond.ai/docs/install/)
  and [the command line](https://opensecond.ai/docs/cli/), `opensecond`, for your assistant from the terminal
- Using it: [servers and runners](https://opensecond.ai/docs/servers/), [channels](https://opensecond.ai/docs/channels/),
  [tasks](https://opensecond.ai/docs/tasks/), [memory](https://opensecond.ai/docs/memory/),
  [connections](https://opensecond.ai/docs/connections/)
- How it's built: [architecture](https://opensecond.ai/docs/architecture/), [the API](https://opensecond.ai/docs/api/)
  and the [decision records](https://opensecond.ai/docs/adr/)
- [Contributing](CONTRIBUTING.md) and [writing docs and research](https://opensecond.ai/docs/writing/)

Research write-ups from the project are at [opensecond.ai/research](https://opensecond.ai/research/), from
[`research/`](research/README.md). The easiest way to write one: tell your ember the topic and your notes, and a
coding session drafts the piece in this format as a pull request for you to edit. To start one yourself,
`cargo xtask research new "<title>"`; [how to write a research piece](https://opensecond.ai/research/how-to-write/).

## Libraries

The server is built on standalone Rust libraries kept in their own repositories. Each has a zero-I/O core and is
pinned by commit in [`Cargo.toml`](Cargo.toml):

- [opensecond/cognition](https://github.com/opensecond/cognition): memory, grounding, belief revision,
  compaction, focus, wake gating, perception and scopes (`opensecond-mnemonic`, `opensecond-ground`,
  `opensecond-revision`, `opensecond-compact`, `opensecond-focus`, `opensecond-wake`, `opensecond-perceive`,
  `opensecond-scope`)
- [opensecond/runtime](https://github.com/opensecond/runtime): machine identity, capabilities, relationship-based
  access, durable execution, the secret vault, fleet liveness, host install and agent turns
  (`opensecond-runtime-identity`, `opensecond-capability`, `opensecond-rebac`, `opensecond-durable`,
  `opensecond-vault`, `opensecond-fleet`, `opensecond-install`, `opensecond-agent-turn`)
- [opensecond/connectors](https://github.com/opensecond/connectors): connector contracts and push/pull ingestion
  (`opensecond-connector-core`, `opensecond-connector-runtime`, `opensecond-connector-github` and more)

## Build

```sh
cargo build --workspace                                      # Rust server, core, CLI, and xtask
cargo run -p opensecond-server                                 # the server
pnpm install --frozen-lockfile
pnpm --filter @opensecond/desktop run dev:electron    # the desktop app
```

The repository is also a Nix flake: `nix run github:opensecond/opensecond#opensecond-server`, a NixOS module for the server
and the runner, and a Home Manager module; see [NixOS and Nix](https://opensecond.ai/docs/nixos/).

The Rust and Node/pnpm toolchains and the quality bar every change passes are in
[CONTRIBUTING.md](CONTRIBUTING.md); the repository's layout is in [docs/architecture.md](docs/architecture.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed
as above, without any additional terms or conditions.
