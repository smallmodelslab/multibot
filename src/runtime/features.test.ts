import { tool } from "ai";
import assert from "node:assert/strict";
import { rename, rm } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { z } from "zod";

import {
  protocol,
  sharedId,
  type Card,
  type Command,
} from "@wrkrsh/multibots-runtime";
import type { HostInfo } from "../shared/peer";
import type { Threads } from "./threads";
import { defineCard, defineFeature } from "./features";
import type { Replica } from "./replica";
import { thread, folder, rested, server, started, type Server } from "./rig";
import { router } from "./route";

// A feature as one is written (README, "Adding a feature"), on servers of
// ./rig.ts.

type Notes = { notes: string[] };
// The notes a thread's user kept, by the card that asked.
type Kept = { [cardId: string]: string };
type NotesCommands = {
  list: { input: null; result: string[] };
  secret: { input: null; result: string | null };
  remember: { input: { note: string; secret?: string }; result: null };
  nudge: { input: { text: string }; result: null };
  suggest: { input: { note: string }; result: Card<{ note: string }> };
};

const none: Notes = { notes: [] };
const notes = defineFeature<NotesCommands>({
  cards: {
    keep: defineCard<{ note: string }>({
      decide: async (card, { choice }, { threadId, host }) => {
        if (choice !== "keep") return;
        await host
          .thread(threadId)
          .update<Kept>("notes/kept.json", {}, (kept) => ({
            ...kept,
            [card.id]: card.data.note,
          }));
        return { wake: `The user kept the note “${card.data.note}”.` };
      },
      text: ({ choice, data, state }) =>
        state === "waiting"
          ? `Keep the note “${data.note}”?`
          : choice === "keep"
            ? `Kept the note “${data.note}”.`
            : `Dropped the note “${data.note}”.`,
    }),
  },
  commands: {
    list: async (_input, { threadId, host }) =>
      threadId
        ? Object.values(
            await host.thread(threadId).read<Kept>("notes/kept.json", {}),
          )
        : (await host.shared.read("notes.json", none)).notes,
    suggest: ({ note }, { threadId, host }) =>
      host.cards.show(threadId!, "keep", { note }),
    nudge: async ({ text }, { threadId, host }) => {
      await host.wake(threadId!, text);
      return null;
    },
    remember: async ({ note, secret }, { host }) => {
      await host.shared.update("notes.json", none, (kept) => ({
        notes: [...kept.notes, note],
      }));
      if (secret) await host.shared.write("notes.sealed", secret);
      return null;
    },
    secret: (_input, { host }) =>
      host.shared.read<string | null>("notes.sealed", null),
  },
  // The newer's notes, then those only the older has.
  merge: (_file, older, newer) => {
    const { notes } = newer as Notes;
    return {
      notes: [
        ...notes,
        ...(older as Notes).notes.filter((note) => !notes.includes(note)),
      ],
    };
  },
  name: "notes",
  prompt: () => "You suggest notes with suggestNote.",
  tools: (run) => ({
    suggestNote: tool({
      description: "Asks the user whether to keep a note.",
      execute: async ({ note }) => {
        await run.card("keep", { note });
        return "Asked.";
      },
      inputSchema: z.object({ note: z.string() }),
    }),
  }),
});

// Whether the model was asked anything that says `words`.
const told = (asked: string[], words: string) =>
  asked.some((each) => each.includes(words));

test("a feature's tool shows a card, and what the user decides wakes the bot", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const one = await started(
    server({
      asked,
      dir,
      features: [notes],
      says: [{ input: { note: "Buy milk" }, tool: "suggestNote" }],
    }),
  );
  const { threads, changes } = one;
  try {
    const { id: threadId } = await threads.handle(thread("Ada"));
    await threads.handle({
      threadId,
      text: "Hello",
      type: "thread.send",
      uploads: [],
    });
    const shown = await rested(one, threadId, 2);

    // The run had the feature's tool and what it tells the bot.
    assert.ok(told(asked, "You suggest notes with suggestNote."));
    assert.ok(told(asked, "Asks the user whether to keep a note."));

    // Its card waits in a message of its own, which says it in plain words,
    // and the bot is marked.
    const message = shown.messages.find(({ cards }) => cards)!;
    const card = message.cards![0]!;
    assert.deepEqual(
      [card.kind, card.state, card.data],
      ["keep", "waiting", { note: "Buy milk" }],
    );
    assert.equal(message.text, "Keep the note “Buy milk”?");
    assert.equal(
      (await threads.handle({ type: "threads.list" })).threads[0]!.waiting,
      1,
    );

    // Deciding it does what its kind does, keeps the outcome, and wakes the
    // bot, which is told what came of the card.
    const decide = (choice: string) =>
      threads.handle({
        threadId,
        cardId: card.id,
        choice,
        messageId: message.id,
        type: "card.decide",
      });
    await decide("keep");
    const after = await rested(one, threadId, 3);
    const decided = after.messages.find(({ cards }) => cards)!.cards![0]!;
    assert.deepEqual(
      [decided.state, decided.choice, decided.text],
      ["done", "keep", "Kept the note “Buy milk”."],
    );
    assert.equal(after.thread.waiting, 0);
    assert.ok(told(asked, "The user kept the note “Buy milk”."));
    assert.ok(told(asked, "Kept the note “Buy milk”."));

    // What it kept is in the bot's folder, and a window is told to ask again.
    assert.deepEqual(
      await threads.handle({
        threadId,
        feature: "notes",
        name: "list",
        type: "feature",
      }),
      ["Buy milk"],
    );
    assert.ok(
      changes.some(
        (change) =>
          JSON.stringify(change) ===
          JSON.stringify({ threadId, feature: "notes" }),
      ),
    );

    // Decided, it stays decided.
    await decide("keep");
    await assert.rejects(decide("drop"), /That is already decided\./);

    // A command about a thread wakes the bot there.
    await threads.handle({
      threadId,
      feature: "notes",
      input: { text: "The notes were exported." },
      name: "nudge",
      type: "feature",
    });
    await rested(one, threadId, 4);
    assert.ok(told(asked, "The notes were exported."));
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("a file in a thread's folder whose write was cut short is finished at the next start", async () => {
  const dir = await folder();
  const one = await started(server({ dir, features: [notes] }));
  try {
    const { id: threadId } = await one.threads.handle(thread("Ada"));
    await one.threads.handle({
      threadId,
      feature: "notes",
      input: { note: "Buy milk" },
      name: "suggest",
      type: "feature",
    });
    const detail = await one.threads.handle({ threadId, type: "thread.get" });
    const message = detail!.messages.find(({ cards }) => cards)!;
    await one.threads.handle({
      threadId,
      cardId: message.cards![0]!.id,
      choice: "keep",
      messageId: message.id,
      type: "card.decide",
    });
    await rested(one, threadId, 2);
    await one.threads.close();
    // As when the runtime dies once the write is recorded, before the file
    // is in its place.
    const file = join(dir, threadId, "notes", "kept.json");
    await rename(file, `${file}.tmp`);
    const again = await started(server({ dir, features: [notes] }));
    try {
      assert.deepEqual(
        await again.threads.handle({
          threadId,
          feature: "notes",
          name: "list",
          type: "feature",
        }),
        ["Buy milk"],
      );
      assert.ok(await again.replica.copy(threadId, "notes/kept.json"));
    } finally {
      await again.threads.close();
    }
  } finally {
    await rm(dir, { force: true, recursive: true });
  }
});

test("what a feature keeps for all the threads reaches every server", async () => {
  const dirs = [await folder(), await folder()];
  let linked = true;
  const all = new Map<string, Server>();
  const others = (hostId: string) => () =>
    new Map(linked ? [...all].filter(([id]) => id !== hostId) : []);
  for (const [at, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        dir: dirs[at]!,
        features: [notes],
        hostId,
        others: others(hostId),
      }),
    );
  const [one, two] = [all.get("one")!, all.get("two")!];
  const ask = (at: Server, name: "list" | "secret") =>
    at.threads.handle({ feature: "notes", name, type: "feature" });
  const listed = async (at: Server) =>
    ((await ask(at, "list")) as string[]).toSorted();
  const remember = (at: Server, input: NotesCommands["remember"]["input"]) =>
    at.threads.handle({
      feature: "notes",
      input,
      name: "remember",
      type: "feature",
    });
  try {
    await started(one);
    await started(two);
    await remember(one, { note: "Milk", secret: "a key" });
    assert.deepEqual(await listed(two), ["Milk"]);
    assert.equal(await ask(two, "secret"), "a key");
    assert.ok(
      two.changes.some(
        (change) =>
          JSON.stringify(change) ===
          JSON.stringify({ threadId: sharedId, feature: "notes" }),
      ),
    );
    // The folder they share is no thread.
    assert.deepEqual(
      (await two.threads.handle({ type: "threads.list" })).threads,
      [],
    );

    // Written apart, the two servers' files are what the feature makes of
    // both once they meet.
    linked = false;
    await remember(one, { note: "Eggs" });
    await remember(two, { note: "Tea" });
    linked = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    for (let tries = 0; tries < 400; tries += 1) {
      if ((await listed(two)).length === 3) break;
      await new Promise((wait) => setTimeout(wait, 5));
    }
    assert.deepEqual(await listed(one), ["Eggs", "Milk", "Tea"]);
    assert.deepEqual(await listed(two), ["Eggs", "Milk", "Tea"]);
    // And there it rests: neither sends the other what it has.
    const settle = () => new Promise((wait) => setTimeout(wait, 100));
    await settle();
    const before = one.changes.length + two.changes.length;
    await remember(one, { note: "Jam" });
    await remember(one, { note: "Oats" });
    await settle();
    assert.equal(one.changes.length + two.changes.length, before + 4);
    assert.deepEqual(await listed(two), ["Eggs", "Jam", "Milk", "Oats", "Tea"]);

    // A server that has the feature answers only the commands it has.
    await assert.rejects(
      one.threads.handle({
        feature: "notes",
        name: "missing",
        type: "feature",
      }),
      /one has no notes missing\./,
    );
  } finally {
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  }
});

test("a server of before a feature is asked nothing of it", async () => {
  const host = (id: string, can: string[]): HostInfo => ({
    can,
    id,
    model: null,
    name: id,
    os: "macOS",
    protocol,
    running: 0,
    screen: null,
    serves: true,
    voice: null,
  });
  const asked: string[] = [];
  const route = (servers: HostInfo[]) =>
    router({
      threads: () => null,
      computer: () => null,
      hostId: "window",
      imessage: () => null,
      peers: {
        call: async (hostId) => {
          asked.push(hostId);
          return "answered";
        },
        handOn: () => Promise.reject(new Error("No bots here.")),
        servers: () => servers,
      },
      replica: {} as Replica,
    });
  const command: Command = { feature: "notes", name: "list", type: "feature" };
  const card: Command = {
    threadId: "b",
    cardId: "c",
    choice: "keep",
    messageId: "m",
    type: "card.decide",
  };
  const before = host("before", []);
  const knows = host("knows", ["notes"]);

  await assert.rejects(route([before])(command), /Update Multibot on before/);
  assert.equal(await route([before, knows])(command), "answered");
  assert.equal(await route([before])(card), "answered");
  assert.deepEqual(asked, ["knows", "before"]);
  // Before Board the server would accept both kinds of prompt and reply in chat.
  const old = route([host("old", ["library"])]);
  await assert.rejects(
    old({
      type: "thread.send",
      threadId: "b",
      board: true,
      text: "Draw",
      uploads: [],
    }),
    /Update Multibot on old/,
  );
  await assert.rejects(
    old({
      type: "feature",
      threadId: "b",
      feature: "library",
      name: "send",
      input: { board: true },
    }),
    /Update Multibot on old/,
  );
  // So is a thread of a feature's own elsewhere.
  const own: Command = { threadId: "notes-1", type: "thread.get" };
  assert.equal(await route([before, knows])(own), "answered");
  assert.equal(asked.at(-1), "knows");

  // A server that lacks the feature passes its command to one that has it.
  const here = {
    handle: async () => "answered here",
    knows: (feature: string) => feature === "other",
  } as unknown as Threads;
  const from = (servers: HostInfo[]) =>
    router({
      threads: () => here,
      computer: () => null,
      hostId: "here",
      imessage: () => null,
      peers: {
        call: async (hostId) => `answered by ${hostId}`,
        handOn: () => Promise.reject(new Error("No bots here.")),
        servers: () => servers,
      },
      replica: {} as Replica,
    });
  assert.equal(await from([before, knows])(command), "answered by knows");
  assert.equal(await from([before])(command), "answered here");
  assert.equal(
    await from([knows])({ ...command, feature: "other" }),
    "answered here",
  );
});

test("what is asked of a feature's own thread elsewhere goes to the feature", async () => {
  const dir = await folder();
  const asked: string[] = [];
  const far = defineFeature({
    elsewhere: async (command, { host }) => {
      asked.push(command.type);
      host.changed(command.threadId);
      return null;
    },
    name: "far",
  });
  const { threads, changes } = await started(server({ dir, features: [far] }));
  try {
    const { id } = await threads.handle(thread("Ada"));
    changes.length = 0;
    await threads.handle({ threadId: "far-1", type: "thread.get" });
    assert.deepEqual(asked, ["thread.get"]);
    // As any thread's change is told, not a feature's.
    assert.deepEqual(changes, [{ threadId: "far-1" }]);
    assert.equal(
      (await threads.handle({ threadId: id, type: "thread.get" }))?.thread.id,
      id,
    );
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});
