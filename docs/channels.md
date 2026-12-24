---
description: Channels are your assistant's separate conversations. Main, the channels you make, handing work between channels, and the off-the-record Dark channel.
---

# Channels

A channel is one conversation with your assistant, with its own history and its own running
session. Every server has **Main**, the channel you start in. Channels are early: this page says
what works now, and more is coming soon.

## Main

Main is where you talk to your assistant day to day, and where it tells you what it noticed: new
messages, a task that needs you, a check-in coming due. The first chat after setup opens it. Main
can't be paused or archived.

## How a channel works

- **One session per channel.** Each channel has its own Claude Code session, kept between turns,
  so a channel picks up where it left off, even after the server restarts. A channel's idle session
  closes after 30 minutes and resumes the same conversation on its next message. Main's stays open.
- **Its own state.** Each channel has its own chat, its own unread mark and its own "working" line.
  Stopping a turn stops that channel's turn only.
- **Its own appointments.** A check-in or a watch your assistant sets in a channel comes back to
  that channel.

## Channels in the sidebar

The desktop app's sidebar has a **Channels** section. A public channel shows `#` before its name,
a private one a lock.

- **Create a channel** with the `+` beside the heading: give it a name, make it **Public** (everyone
  in the Space can see and join it) or **Private** (only its members know it exists), and pick the
  Agents in it. Each Agent is **Active**, **Listen** or **Mention only**.
- **Filter** the list by name, or use **Channel options** to sort it (A → Z or recent activity),
  show only unread channels, browse every channel or manage your Agents.
- **Right-click** a channel to star it, which puts it under **Starred**, or to set its icon and
  notifications.

## Between channels

Your assistant can hand something to another channel with its `room_send` tool. It lands there as a
note and wakes that channel's session, which carries it on. Its `rooms` tool reads what was said in
every channel since a time, for a brief that covers them all. When a message names a task's key,
your assistant also sees what the other channels said about that task in the last two days.

The tools and the server's API still call a channel a room: `/api/rooms`, the `room` field and
`room_send` are the same thing as a channel here.

## Between agents

Agents are not rooms. `room_send` stays strictly scoped to rooms/channels where the caller is a
member (keeping Space, membership, and guest-isolation policies intact). For direct
agent-to-agent messages, internal agents use `agent_send` with the recipient's agent id (or exact
display name) to deliver an urgent `"agent"` wake event directly to that agent without joining its
private DM room or gaining read access to its private DM history. External-principal agents remain
strictly bounded to their own non-Personal Space and cannot directly message internal agents or
`main`. Use `thread_delegate` for bounded delegated work; `agent_dm` stays reserved for
human-owner 1:1 DM rooms.

## The Dark channel

The Dark channel is a plain chat with a model, off the record: your assistant never sees it, and it
isn't part of what your assistant remembers. It's kept in its own file beside the server's database
and left out of backups.

The desktop and mobile apps don't show the Dark channel for now: it isn't in the sidebar, the
command palette or Settings, and an `opensecond://dark` link opens Main. The server still keeps it,
and its routes under `/api/dark` answer as before. It needs a model configured on the server
(`--dark-model-url`); `DELETE /api/dark` deletes everything said there.

## Coming later

- **Channels for the people you live with**, each with their own channel and a tool set scoped to
  them. The server's routes for them exist, but they answer "not available yet".

## See also

- [Getting started](getting-started.md)
- [Tasks and plans](tasks.md)
- [Memory](memory.md)
- [ADR 0014: a CLI session per channel](adr/0014-agent-runtime-and-wake-rule.md)
- [ADR 0027: agents and approvals](adr/0027-agents-and-approvals.md)
- [ADR 0022: side apps](adr/0022-side-apps.md)
- [api.md: the state and its rooms](api.md#the-state)
