---
description: Install OpenSecond, set up your OpenSecond server, choose what your assistant thinks with, and pair your phone.
---

# Getting started

OpenSecond is a source-available personal assistant you run yourself. Your assistant lives on a
computer you own (your OpenSecond server), and you talk to it from the desktop app and the phone
app. This page takes you from download to your first message.

> **OpenSecond is in alpha.** Expect rough edges and changes between releases. Your data stays on
> your own server.

## What works today

- **Works:** the desktop app for macOS and Windows with the server inside, the phone app in
  testing, pairing, your assistant with Claude or another model provider, Gmail (read-only), Slack
  (sends only after you OK them), Chrome in its own tab group, the Mac helper, in-app updates,
  and the server on its own for Linux, macOS and Windows.
- **Coming:** the beta, the relay (so the phone reaches your server from anywhere), signed Windows
  builds, and the store apps.

## What you need

- **A computer for the server.** The desktop app runs the server for you on macOS 13 or later
  (Apple silicon or Intel) and on 64-bit Windows 10 or 11. You can also run the server on its own
  on Linux, macOS or Windows, on a computer that stays on.
- **Something for it to think with.** The included starter AI works with nothing else to set up.
  You can also use a plan you already pay for (Claude Code with a Claude Pro or Max plan, or
  ChatGPT and Codex), an API key for Anthropic, OpenAI, DeepSeek or OpenRouter, or a local Ollama.
  See [Connections](connections.md#model-providers).
- **Optional: a phone.** The iPhone and Android apps are in testing and not in the stores yet.

## Install

Every build is a release on [GitHub](https://github.com/opensecond/opensecond/releases), and the
[download page](https://opensecond.ai/download/) picks the right file for you.

- **macOS:** open `OpenSecond-V-macos-arm64.dmg` (Apple silicon) or `OpenSecond-V-macos-x64.dmg`
  (Intel) and drag OpenSecond onto Applications.
- **Windows:** run `OpenSecond-V-windows-x64.exe`. The installer isn't code-signed yet, so check it
  against `SHA256SUMS` first, and choose **More info**, then **Run anyway** if SmartScreen stops it.
- **The server on its own:** unpack the `opensecond-server` archive for your system.

[Installing OpenSecond](install.md) has every file, how to check a download's signature, and how
updates work.

## First run

The desktop app opens on **Welcome to OpenSecond**, with one button.

1. **Get started** sets up this computer: the app starts the server inside it, pairs itself with
   it, and you type nothing. If you already run OpenSecond on another computer, choose **Connect**
   under the button instead, then sign in to your account or choose **Pair with a code** and type
   the server's address and a pairing code from it.
2. **How should OpenSecond think?** The app first checks this computer for AI you already have.
   If it finds Claude Code signed in to a Claude plan, it says **You're all set to go** and one
   click uses that plan. Otherwise pick one of three cards:
   - **Start free right now:** the included starter AI, ready in seconds.
   - **Use an AI plan you pay for:** Claude Pro or Max, or ChatGPT and Codex, with a guided
     sign-in.
   - **100% Private / Bring your own:** a local Ollama model on this device, or an API key.

   A key is checked before it's saved, and it stays on your server. You can change the choice any
   time in **Settings › Providers**.
3. **Your first chat.** The Main channel opens with a short welcome: **Connect my phone**, **Pick name
   & theme** and **Start my first task**. Send your first message whenever you like.

### Keeping it running

With the server inside the app, two switches in **Settings › Devices** keep it available:
**Keep service running when window closes** and **Start automatically at login**. On macOS the
server then runs as a launch agent, and on Linux as a systemd user unit. On Windows it runs only
while OpenSecond is open for now. [Servers and runners](servers.md) has the details.

### Running the server on its own

On a computer that stays on, start the server, then make a pairing code in a second terminal:

```sh
OPENSECOND_AGENT_COMMAND=claude ./opensecond-server   # serve; Claude Code must be installed
./opensecond-server pair                            # a code that works once, for ten minutes
```

In the desktop app, choose **Connect**, then **Pair with a code**, and type the server's address
and the code. By default the server listens on `127.0.0.1:18990`, so only its own computer reaches
it. To reach it from other devices, listen on an address they can reach (`--listen`, or
`OPENSECOND_LISTEN`), such as your home network or a VPN, or give it an HTTPS address of your own.
[connect.md](connect.md) explains the routes, and `opensecond-server --help` lists every setting.

## Pairing a phone

Every device gets in by pairing: a one-time code that works once, for ten minutes.

1. In the desktop app, open **Settings › Devices** and choose **Pair a companion device**, or choose
   **Connect my phone** in the first chat's welcome. On the server's computer,
   `opensecond-server pair` works too.
2. In the phone app, scan the QR code, paste the pairing link, or type the server's address and
   the code.

Your phone has to reach the server over the network. The server inside the desktop app listens on
its own computer only, so for now your phone reaches it only through an address you set up in
front of it, such as your home Wi-Fi or [Tailscale](https://tailscale.com). A server you run on its
own can listen on an address your phone reaches directly. The relay, which will let your phone
reach your server from anywhere, is coming.

**Settings › Devices** lists every signed-in device, and you can sign any of them out there.

## Connecting your first account

Your model provider is the one connection your assistant needs. You picked it in the first run;
change it any time in **Settings › Providers**.

After that, Chrome is the quickest to add: choose **Connect** on its tile, or open **Settings ›
Chrome Profiles** and add a profile. Your assistant then works in its own tab group in that
profile. Gmail (read-only) and Slack take a few more steps on the server.
[Connections](connections.md) walks through each one.

## Where to go next

- [Servers and runners](servers.md): where your assistant runs, and how it reaches other machines.
- [Channels](channels.md): Main and the other conversations.
- [Tasks and plans](tasks.md): the work you and your assistant share.
- [Memory](memory.md): what your assistant remembers, and how to correct or forget it.
- [Connections](connections.md): Gmail, Slack, Chrome, your Mac and more.

Found a bug? Report it in [GitHub Issues](https://github.com/opensecond/opensecond/issues). Report
security issues as [SECURITY.md](../SECURITY.md) says.

## See also

- [Installing OpenSecond](install.md)
- [How a client picks a route](connect.md)
- [Architecture](architecture.md)
- [ADR 0030: the server inside the app](adr/0030-the-hut-inside-the-app.md)
- [ADR 0028: the agent's model provider](adr/0028-agent-model-providers.md)
