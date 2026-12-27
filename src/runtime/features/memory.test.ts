import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { thread, folder, rested, server, started, type Server } from "../rig";
import { memory } from "./memory";

type Call = { input: unknown; tool: string };

// Servers that reach each other while `linked`, and a way to talk to their
// threads: `talk` has a thread's model call a tool when one is given, and
// settles with what the bot's instructions said when it was asked.
const servers = async (names: string[]) => {
  const link = { on: true };
  const all = new Map<string, Server>();
  const models = new Map<string, { asked: string[]; says: Call[] }>();
  const dirs: string[] = [];
  for (const hostId of names) {
    const dir = await folder();
    dirs.push(dir);
    const model = { asked: [], says: [] };
    models.set(hostId, model);
    all.set(
      hostId,
      server({
        ...model,
        dir,
        features: [memory],
        hostId,
        others: () =>
          new Map(link.on ? [...all].filter(([id]) => id !== hostId) : []),
      }),
    );
  }
  for (const each of all.values()) await started(each);
  const talk = async (
    at: string,
    threadId: string,
    tool?: string,
    input = {},
  ) => {
    const { threads } = all.get(at)!;
    const { asked, says } = models.get(at)!;
    const before = await threads.handle({ threadId, type: "thread.get" });
    const from = asked.length;
    if (tool) says.push({ input, tool });
    await threads.handle({
      threadId,
      text: "Hi",
      type: "thread.send",
      uploads: [],
    });
    await rested(
      all.get(at)!,
      threadId,
      before!.messages.filter(({ role }) => role === "bot").length + 1,
    );
    const [prompt] = JSON.parse(asked[from]!) as [{ content: string }[]];
    const last = JSON.parse(asked.at(-1)!) as [unknown[]];
    return {
      read: JSON.stringify(prompt.at(-1)),
      result: JSON.stringify(last[0].at(-1)),
      system: prompt[0]!.content,
    };
  };
  return {
    all,
    link,
    stop: async () => {
      for (const each of all.values()) await each.threads.close();
      for (const dir of dirs) await rm(dir, { force: true, recursive: true });
    },
    talk,
  };
};

const idOf = (system: string, text: string) =>
  new RegExp(`"id":"([^"]+)","text":"${text}`).exec(system)![1]!;

test("what is remembered in one thread is known in every other", async () => {
  const { all, stop, talk } = await servers(["one"]);
  const { threads } = all.get("one")!;
  try {
    await threads.welcome();
    const ada = threads.bot().main;
    const bob = (await threads.handle(thread("Bob"))).id;
    await talk("one", ada, "remember", {
      memories: [
        { kind: "about_user", text: "Their name is Max." },
        { kind: "rule", text: "Ask before any email." },
        {
          day: "2025-11-03",
          id: null,
          kind: "log",
          text: "Bought the 2-day pass.",
        },
      ],
    });
    const { system } = await talk("one", ada);
    assert.match(system, /"2025-11-03".*Bought the 2-day pass\./);
    assert.match(system, /Ask before any email\./);
    const { system: other } = await talk("one", bob);
    assert.match(other, /Their name is Max\./);
    assert.match(other, /Ask before any email\./);

    const found = await talk("one", ada, "search_memory", {
      words: "2025-11 pass",
    });
    assert.match(found.result, /Bought the 2-day pass\./);
    assert.doesNotMatch(found.result, /email/);

    // Put right in another thread.
    await talk("one", bob, "remember", {
      memories: [
        {
          kind: "about_user",
          replaces: idOf(other, "Their name is Max"),
          text: "Their name is Maxine.",
        },
      ],
    });
    const next = await talk("one", ada, "forget", {
      ids: [idOf(system, "Ask before any email")],
    });
    // Told once in the conversation too, which said otherwise.
    assert.match(next.read, /out of date: Their name is Maxine\./);
    const { read, system: after } = await talk("one", ada);
    assert.doesNotMatch(read, /Maxine/);
    assert.match(after, /Their name is Maxine\./);
    assert.doesNotMatch(after, /name is Max\.|Ask before any email/);

    // It outlives the thread it was learned in.
    await threads.handle({ threadId: bob, type: "thread.delete" });
    assert.match((await talk("one", ada)).system, /Maxine/);
  } finally {
    await stop();
  }
});

test("what is remembered on one server and forgotten on another stays so once they meet", async () => {
  const { all, link, stop, talk } = await servers(["one", "two"]);
  const [one, two] = [all.get("one")!, all.get("two")!];
  const about = (text: string) => ({
    memories: [{ kind: "about_user", text }],
  });
  try {
    link.on = false;
    const ada = (await one.threads.handle(thread("Ada"))).id;
    const bob = (await two.threads.handle(thread("Bob"))).id;
    await talk("one", ada, "remember", about("They live in Montreal."));
    link.on = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    const { system } = await talk("two", bob);
    link.on = false;
    await talk("one", ada, "remember", about("They are out on Fridays."));
    await talk("two", bob, "forget", {
      ids: [idOf(system, "They live in Montreal")],
    });
    link.on = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    await new Promise((wait) => setTimeout(wait, 100));
    for (const [at, threadId] of [
      ["one", ada],
      ["two", bob],
    ] as const) {
      const { read, system: now } = await talk(at, threadId);
      // Told in its conversation what another thread saved, however late it
      // came.
      assert.equal(
        /out of date: They are out on Fridays/.test(read),
        threadId === bob,
      );
      assert.match(now, /out on Fridays/);
      assert.doesNotMatch(now, /Montreal/);
    }
  } finally {
    await stop();
  }
});

test("what a Grok Bot remembered comes with it", async () => {
  const { all, stop, talk } = await servers(["one"]);
  const { threads } = all.get("one")!;
  try {
    await threads.handle(thread("Ada"));
    const { id } = await threads.handle({
      recipe: {
        memory: [
          { content: "Use the work card.", kind: "rule" },
          {
            content: "Booked the trip.",
            createdAt: "2026-04-05",
            kind: "log",
          },
          {
            content: "Filed the receipts.",
            createdAt: "2026-03-02T12:00:00Z",
            kind: "log",
          },
        ],
        plugins: [],
        profile: { description: "Handles expenses.", name: "Expenses" },
        routines: [],
        skills: [],
      },
      type: "thread.import",
    });
    const { system } = await talk("one", id);
    assert.match(
      system,
      /rules the user gave you[^\n]*In “Expenses”: Use the work card\./,
    );
    assert.match(system, /"2026-03-02"[^}]*Filed the receipts\./);
    assert.match(system, /"2026-04-05"[^}]*Booked the trip\./);
    const detail = await threads.handle({ threadId: id, type: "thread.get" });
    assert.equal(detail!.thread.instructions, "Handles expenses.");
    assert.deepEqual(detail!.files, []);
  } finally {
    await stop();
  }
});
