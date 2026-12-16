---
description: Run the OpenSecond server and runner on NixOS, and the command line anywhere Nix runs, from the repository's flake.
---

# NixOS and Nix

The repository is a Nix flake, `github:opensecond/opensecond`. It builds the server, the runner and the command line from
source, with the Rust toolchain `rust-toolchain.toml` pins, and has a NixOS module for the server and the runner and a
Home Manager module for the runner as your own user.

| Output                              | What it is                                                                             |
| ----------------------------------- | -------------------------------------------------------------------------------------- |
| `packages.<system>.opensecond`        | The command line, `opensecond` ([cli.md](cli.md))                                        |
| `packages.<system>.opensecond-server` | The server, your OpenSecond server; also `packages.<system>.default`                   |
| `packages.<system>.opensecond-runner` | The runner ([Servers and runners](servers.md))                                                        |
| `nixosModules.default`              | `services.opensecond` and `services.opensecond-runner`                                     |
| `homeManagerModules.default`        | `programs.opensecond` and `services.opensecond-runner` (a systemd user service)            |
| `overlays.default`                  | The three packages, as `pkgs.opensecond`, `pkgs.opensecond-server`, `pkgs.opensecond-runner` |
| `devShells.<system>.default`        | The Rust toolchain, Node.js 22 and pnpm, for working on OpenSecond                       |

Systems: `x86_64-linux`, `aarch64-linux` and `aarch64-darwin`. Nothing is in a binary cache, so the first build compiles
the workspace, which takes a few minutes.

## Try it

```sh
nix run github:opensecond/opensecond#opensecond -- --help
nix run github:opensecond/opensecond#opensecond-server -- --help
nix profile install github:opensecond/opensecond#opensecond    # keep the command line
```

`github:opensecond/opensecond` follows `main`. To build a release instead, name its tag:
`github:opensecond/opensecond/v0.1.0-alpha.1`.

## The server on NixOS

Add the flake to your system's `flake.nix` and import its module:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    opensecond.url = "github:opensecond/opensecond";
    opensecond.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, opensecond, ... }: {
    nixosConfigurations.server = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        opensecond.nixosModules.default
        ./configuration.nix
      ];
    };
  };
}
```

Then, in `configuration.nix`:

```nix
{ lib, pkgs, ... }:
{
  # Claude Code is unfree in nixpkgs.
  nixpkgs.config.allowUnfreePredicate = pkg: lib.getName pkg == "claude-code";

  services.opensecond = {
    enable = true;
    # The agent CLI and the tools its sessions use, on the service's PATH.
    extraPackages = [ pkgs.git pkgs.claude-code pkgs.ffmpeg ];
    environment.OPENSECOND_TIME_ZONE = "Europe/Berlin";
  };
}
```

After `nixos-rebuild switch`, the server listens on `127.0.0.1:18990` as the `opensecond` user, with its database, machine
key and secrets in `/var/lib/opensecond`. Sign Claude Code in once as that user, then pair your first device:

```sh
sudo -u opensecond -H claude            # sign in, then quit
sudo opensecond-server-ctl pair         # a code that works once, for ten minutes
```

`opensecond-server-ctl` is `opensecond-server` as the service runs it: its user, data directory and environment. Use it for
the server's other commands too, such as `opensecond-server-ctl pair-runner` or `opensecond-server-ctl id`.

### Reaching it from your devices

The server listens on this machine only until you say otherwise. To reach it over your network or a VPN:

```nix
services.opensecond = {
  bind = "0.0.0.0";
  openFirewall = true;
  publicUrl = "http://server.lan:18990";
};
```

For your own HTTPS address, keep the default `bind` and put a reverse proxy in front, for example
`services.caddy.virtualHosts."server.example.com".extraConfig = "reverse_proxy 127.0.0.1:18990";`, with `publicUrl`
set to `https://server.example.com`. [connect.md](connect.md) has the ways a device can reach its server.

### Options

| Option            | Default              | What it sets                                                                |
| ----------------- | -------------------- | --------------------------------------------------------------------------- |
| `enable`          | `false`              | The `opensecond` service                                                      |
| `package`         | this flake's         | The `opensecond-server` package                                               |
| `dataDir`         | `/var/lib/opensecond`  | The database (`--database-url`), the secrets (`--secrets-dir`), the key     |
| `bind`, `port`    | `127.0.0.1`, `18990` | `--listen`                                                                  |
| `publicUrl`       | `null`               | `--public-url`                                                              |
| `openFirewall`    | `false`              | Opens `port`                                                                |
| `user`, `group`   | `opensecond`           | Made when left at the default                                               |
| `environment`     | `{ }`                | More `OPENSECOND_*` variables; `opensecond-server --help` lists them all        |
| `environmentFile` | `null`               | A file of `NAME=value` lines, for values that shouldn't be in the Nix store |
| `extraArgs`       | `[ ]`                | More flags for `opensecond-server serve`                                      |
| `extraPackages`   | `[ pkgs.git ]`       | Programs on the service's `PATH`                                            |

The service is hardened: a read-only system, a private `/tmp` and devices, no capabilities (unless `port` is below 1024)
and the system-service set of system calls. It isn't run with `MemoryDenyWriteExecute`, since the agent CLIs it starts
run on Node.js. To give it more, set `systemd.services.opensecond.serviceConfig` yourself, for example
`ReadWritePaths = [ "/srv/projects" ];` for a folder its sessions work in.

Builds from source have no opensecond.ai account settings, so linking the server to an account is off unless you set them
(`OPENSECOND_ACCOUNT_ISSUER`, `OPENSECOND_ACCOUNT_CLIENT_ID`, `OPENSECOND_RELAY_DOMAIN`) in `environment`.

## The runner on NixOS

The runner runs coding-agent sessions on a machine for a server ([Servers and runners](servers.md)). As a system service:

```nix
services.opensecond-runner = {
  enable = true;
  server = "https://server.example.com";
  extraPackages = [ pkgs.git pkgs.claude-code ];
  # OPENSECOND_PAIR_CODE=ABCD-1234, from `opensecond-server pair-runner` on the server's computer.
  environmentFile = "/run/secrets/opensecond-runner.env";
};
```

On its first start an unpaired runner pairs with the code in `environmentFile`; the code works once, so it can stay in
the file afterwards or be taken out. Without one, pair by hand: `sudo opensecond-runner-ctl pair --server URL --code
CODE --no-service`. Check it with `sudo opensecond-runner-ctl status`, and sign its accounts in with `sudo
opensecond-runner-ctl accounts login default`.

The runner keeps its settings in `config.json` in its home (`dataDir`, `/var/lib/opensecond-runner`), which pairing
writes to. `settings` is merged into that file at every start, `bind` becomes its `listen` list, and `port` is
`OPENSECOND_RUNNER_PORT`:

```nix
services.opensecond-runner = {
  bind = [ "127.0.0.1" "192.0.2.10" ];
  openFirewall = true;
  settings = {
    advertise = "http://192.0.2.10:8806";
    worktreesDir = "~/worktrees";
  };
};
```

A runner dials out to its server unless it's paired with an `advertise` address, so it needs no open port by default.
Its other options are `user`, `group`, `name` (`OPENSECOND_RUNNER_NAME`), `environment` and `package`. Its daemon,
`opensecond-runner run`, takes no flags: everything is in `config.json` and the environment.

Sessions run as the runner's user, with that user's folders and agent logins. To have them work in your own folders, set
`user` to your own, or run the runner with Home Manager instead.

## The runner and the command line with Home Manager

```nix
{
  inputs.opensecond.url = "github:opensecond/opensecond";
  # ...
  homeConfigurations.me = home-manager.lib.homeManagerConfiguration {
    # ...
    modules = [
      opensecond.homeManagerModules.default
      ({ pkgs, ... }: {
        programs.opensecond.enable = true;
        services.opensecond-runner = {
          enable = true;
          server = "https://server.example.com";
          extraPackages = [ pkgs.git ];
        };
      })
    ];
  };
}
```

The runner then runs as a systemd user service, `opensecond-runner.service`, with its home in
`~/.local/share/opensecond-runner`, as it has without Nix. Its `PATH` has `extraPackages` first, then your profile,
`~/.local/bin` and the system's, so it finds the `claude` you already use. Pair it once with `opensecond-runner pair
--server URL --code CODE --no-service`, or with `environmentFile` as on NixOS. Don't run `opensecond-runner install` or
`opensecond-runner service install` here: they write a unit of the same name that Home Manager manages. On a machine you
aren't logged in to, keep it running with `loginctl enable-linger`.

The runner service is for Linux. On macOS the module installs the command line only; set up the runner with
`opensecond-runner install`, which makes a launchd agent.

## Release binaries on NixOS

The runner and command line on [GitHub Releases](https://github.com/opensecond/opensecond/releases) are static binaries and
run on NixOS as they are. The server's Linux binary links glibc dynamically, so it needs
[`programs.nix-ld.enable = true;`](https://search.nixos.org/options?query=programs.nix-ld), or use the flake's package.

## Working on OpenSecond with Nix

`nix develop` opens a shell with the pinned Rust toolchain, Node.js 22 and pnpm; the rest is as
[CONTRIBUTING.md](../CONTRIBUTING.md) says. When `rust-toolchain.toml` moves to a new Rust release, run
`nix flake update rust-overlay` so the flake knows it. `nix flake check` evaluates the packages for every system and
both services as a NixOS system.
