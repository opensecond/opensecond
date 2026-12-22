---
description: Install, use and extend OpenSecond, the source-available personal assistant you run on your own computer.
---

# OpenSecond docs

OpenSecond is a source-available personal assistant you run yourself: a desktop app, a phone app, and the server they talk
to, your OpenSecond server. These docs cover installing it, using it, and how it's built. They live in the repository beside
the code and change with it; every page has an edit link.

> **OpenSecond is in alpha.** It's early and changing fast. Where a page describes something that isn't built yet, it
> says so.

## Start here

- [Getting started](getting-started.md): install the app, set up your server, pair your phone.
- [Install](install.md): every download, the server on its own, checking a download, updates.
- [The command line](cli.md): `opensecond`, your assistant from the terminal.
- [NixOS and Nix](nixos.md): the server and the runner as NixOS services, from the repository's flake.

## Using OpenSecond

- [Servers and runners](servers.md): the machines your assistant runs on.
- [Channels](channels.md), [Tasks and plans](tasks.md), [Memory](memory.md).
- [Connections](connections.md): the accounts and services it works with.

## How it works

- [Architecture overview](architecture.md): the repository, the server, the apps and how they fit.
- [The HTTP and SSE API](api.md): the contract between the server and its apps.
- [How a client picks a route](connect.md), [the account directory](directory.md), [the relay protocol](relay.md)
  and [sealed sessions](sealed.md): how a device reaches its server.
- [Decisions](adr/README.md): the architecture decision records, each with its reasons.

## Contributing

- [Contributing](../CONTRIBUTING.md): the toolchain, the quality bar and how pull requests land.
- [Writing docs and research](writing.md): how to add a page here or a piece to [research](../research/README.md).
- [Releasing](releasing.md): how a release is made.
