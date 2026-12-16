---
description: Your OpenSecond server, the server inside the desktop app, runners on other machines, and the accounts your assistant uses.
---

# Servers and runners

Your OpenSecond server is the computer your assistant lives on. It runs `opensecond-server`, which
keeps your chats, tasks and accounts and runs your assistant. Every app you use, on the desktop or
the phone, is a window onto that one server. Runners are optional: they let your assistant run
coding sessions on other machines of yours.

## The server

You can run the server in two places:

- **Inside the desktop app.** The Mac and Windows apps carry the server in their bundle. Press
  **Get started** when you first open the app, and it starts the server on this computer and pairs
  itself with it.
- **On its own.** Run the `opensecond-server` archive for Linux, macOS or Windows on a computer that
  stays on, such as a home server or a spare Mac, and pair your apps with it. See
  [Installing OpenSecond](install.md#the-server-on-its-own).

Either way it's the same program, with the same data and the same rules for who gets in. The
first device gets in with a pairing code made on the server's own computer (`opensecond-server pair`);
later devices with a code from a device that is already signed in, or another one from the server.

## The server inside the app

When the app runs your server, it keeps the server's files apart from its own:

| System | Data | Log |
| --- | --- | --- |
| macOS | `~/Library/Application Support/OpenSecond/Hut/` | `~/Library/Logs/OpenSecond/hut.log` |
| Windows | `%LOCALAPPDATA%\OpenSecond\Hut\` | `%LOCALAPPDATA%\OpenSecond\Logs\hut.log` |
| Linux | `~/.local/share/opensecond/hut/` | `~/.local/state/opensecond/hut.log` |

The data folder holds the database, the machine's key and the secrets folder. On macOS and Linux
it's readable by your user account only.

- **Its port.** The server listens on `127.0.0.1:18990`, on this computer only. If something else
  already uses that port, the app tries the next ones and remembers the one it picked. A server
  left running from an earlier start is found and reused, but only once it proves it's this
  computer's server.
- **Keeping it running.** Two switches under **Settings › Devices**: **Keep service running when
  window closes** and **Start automatically at login**. On macOS the server then runs as a launch
  agent, and on Linux as a systemd user unit. With both off, or on Windows for now, it runs only
  while OpenSecond is open.
- **Updates.** An app update brings a newer server. The next start restarts the server once on
  the new build.
- **Your assistant.** The app runs the server with Claude Code when it finds `claude` on this
  computer. Without it, the server still starts; pick another model provider in
  **Settings › Providers**.

## Where the work runs

Your assistant runs on the server. Each channel has its own Claude Code session, kept between turns,
and each task your assistant works on gets a worker: a session of its own whose tools reach only
that task. You can pause your assistant, or stop one channel's turn, from the apps.

## Runners

A runner is a program on another of your machines that runs coding-agent sessions. The server
drives each runner over the runner's own HTTP API, and the runner tells the server what happens:
each session's changes, and a sample of its machine every 20 seconds.

What you get with runners:

- **Sessions.** Your assistant can start a coding session on a runner for a task, follow it, read
  its transcript and reply. You can open your own sessions too, picking the machine, folder and
  branch.
- **Machines.** **Settings › Devices › Machines** shows each machine's state and capacity. Your assistant
  skips a machine that is offline or too full.
- **Switches.** The MCP servers and skills you turn off in Settings are pushed to every runner, so
  their sessions follow them too.

How a runner is set up:

- The server reaches each runner at an address you give it: `--runner NAME=URL`, with
  `--runner-name NAME=WORDS` for how the apps name its machine.
- Each runner has its own token, listed in the file `--runner-tokens` names, one `NAME=TOKEN`
  line per runner. A new line works without a restart, and deleting a line revokes it.
- The path between them has to be one you trust: HTTPS with a certificate that is checked, or a
  network that already limits who connects, such as loopback, a VPN or a private network. A
  runner with a code never goes through the relay.
- A computer signed in to the same opensecond.ai account can join your Home as a **Device** with
  no code: the app links it to the account as a Device of that Home, and its runner joins
  (`opensecond-runner join`). The Home asks the account directory whether that computer is one of
  its Devices, and the runner then reaches it only through the relay, in sealed sessions
  (sealed.md, "POST /api/auth/pair/sealed/account"). A phone or a desktop app that only uses
  the Home's chats pairs the same way with no code and needs no Device link: being signed in to
  the Home's account is enough.

The runner program is [`opensecond-runner`](../crates/opensecond-runner/README.md): one binary per
platform that drives Claude Code (and optionally an ACP agent such as `agy`) through its command
line and runs as a service on its machine. Its README has the install steps (including
`--install-agents` and the `install-agents` helper scripts) and its commands. To pair one with your
server, make a one-time code on the server's computer with `opensecond-server pair-runner` and give
it to the runner's installer, or run `opensecond huts add` from a signed-in computer
([the command line](cli.md)). The decisions are in
[ADR 0017](adr/0017-runners-machines-and-accounts.md) (the server's side, also in
[api.md](api.md#runners)) and [ADR 0033](adr/0033-the-runner-in-rust.md) (the runner's).

## Accounts

Your assistant thinks through a model provider you choose in the app, or through Claude Code
logins on the server. You can give the server several logins (`OPENSECOND_AGENT_ACCOUNTS`). When
one runs out of usage in the middle of a turn, the session moves to the next login with usage left and
carries on.

Runners keep their own accounts and check their own use. The server reads each runner's list every
minute and unifies failover configuration under **Settings › Failover pools** (`/api/pools`)
alongside **Settings › Providers** (`/api/providers`), showing active limits, quota usage,
and failover history across devices.

Some builds also have an optional opensecond.ai account, under **Settings › Account**. It lists
your machines on every device you sign in on, each a Home or a Device of one, and is how
machines use the relay. Signing in on a second computer offers to join your Home as a Device,
or to start a separate Home. Phones and other apps still get into a Home only by pairing.

## See also

- [Getting started](getting-started.md)
- [Tasks and plans](tasks.md)
- [Connections](connections.md)
- [Installing OpenSecond](install.md)
- [ADR 0030: the server inside the app](adr/0030-the-hut-inside-the-app.md)
- [ADR 0017: runners, machines and accounts](adr/0017-runners-machines-and-accounts.md)
- [ADR 0014: the agent runtime](adr/0014-agent-runtime-and-wake-rule.md)
- [Architecture](architecture.md)
