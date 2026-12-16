---
description: What your assistant remembers (facts, notes, lessons), how it searches everything it has seen, and how you correct or forget what it knows.
---

# Memory

Your assistant remembers in a few plain ways: facts about you kept as small files on your server, your
quick notes and its diary, lessons from your corrections, and one search over everything it has
seen. All of it stays on your server. You can read, fix and forget what it knows from the apps.

## Facts

A fact is one short Markdown file in the `context/` folder beside the server's database, grouped by
category: People, Work, Money, Preferences, Health & habits, Home & family, and Projects. Your
assistant writes them as it learns, and a person's card also keeps what is going on with them now.

Because facts are files, you can read them, back them up, or keep the folder in a git repository
of your own. The server only writes files; it keeps no history of them.

## Seeing and fixing what it knows

Open **Settings › About You & Memory** on the desktop, or About you on the phone.

- **Search** what your assistant knows.
- **Edit** a fact to open **Fix a fact**. Write what's true, and your assistant uses your version from
  then on.
- For a person, turn on the switch that wakes your assistant when they write, to hear right away
  when they message you.
- **Forget** a fact, once you confirm. Its file is deleted and your assistant stops using it.

Forgetting a fact removes the fact. Chats where it came up stay in the chat's history.

## Notes and the diary

**Quick Note** (File › Quick Note on the desktop) is for short notes to your assistant. A note is kept
on your device and sent when the server can be reached, so it works offline. New notes ride along
with your assistant's next turn in Main. Your assistant writes one diary entry a day, and the **Diary**
window shows them with your notes.

## Learning from you

When you correct your assistant, it logs the correction and may turn it into a lesson. A new lesson is
on trial for 14 days. **Learning from you**, under About You & Memory, lists the
lessons on trial: **Keep** one to follow it from now on, or **Drop** it so your assistant stops
following it. Lessons, kept and on trial, go into your assistant's instructions when a session
starts.

## Recall

Recall is one search over everything your assistant has seen, so something that never became a fact
can still be found, even in other words than the ones used at the time. It covers:

- your chats with your assistant;
- your quick notes and its diary;
- the facts;
- tasks and their history;
- voice notes it transcribed;
- agent session transcripts, when the server is told where they are (`--transcripts`).

It searches two ways and merges the results:

- **By words**, with SQLite's full-text search. This always works.
- **By meaning**, with an embedding model you run, such as Ollama or a llama.cpp server. Point the
  server at its OpenAI-style endpoint with `--embed-url` (and `--embed-model` if it serves several).
  Without one, recall searches by words alone and says so.

The index lives in the server's own database and is brought up to date every minute. It can always
be rebuilt from its sources.

## What it doesn't remember

- **The Dark channel.** Everything said there is off the record: your assistant never sees it, and recall
  doesn't index it. See [Channels](channels.md#the-dark-channel).
- **Your memory, for agents you share.** An agent you set up for someone else keeps facts of its
  own, apart from yours, and doesn't get recall over everything.

## Coming later

Memory is changing. A newer design for what your assistant keeps and recalls is in the works, and this
page will follow it once it ships.

## See also

- [Channels](channels.md)
- [Tasks and plans](tasks.md)
- [Connections](connections.md)
- [ADR 0016: memory and recall](adr/0016-memory-and-recall.md)
- [ADR 0014: the agent runtime](adr/0014-agent-runtime-and-wake-rule.md)
