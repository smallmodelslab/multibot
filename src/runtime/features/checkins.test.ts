import { jsonSchema, tool } from "ai";
import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import type { Message, Plugin } from "@wrkrsh/multibots-runtime";
import type { SuggestedRoutine } from "../../shared/features/checkins";
import {
  thread,
  folder,
  idle,
  noPlugins,
  rested,
  server,
  started,
  type Said,
} from "../rig";

const hour = 3_600_000;
// A Thursday's morning in the rig's time zone.
const morning = Date.UTC(2026, 11, 10, 9, 30);

test("the main thread checks in, only to offer", async (t) => {
  const dir = await folder();
  const asked: string[] = [];
  const says: Said[] = [];
  const gmail: Plugin = {
    logo: null,
    name: "Gmail",
    slug: "gmail",
    status: "connected",
  };
  const runner = "COMPOSIO_MULTI_EXECUTE_TOOL";
  // What went out to an app.
  const sent: string[] = [];
  const no = () => Promise.reject(new Error("Not through a draft."));
  const plugins = {
    ...noPlugins,
    apps: async () => [gmail],
    forBots: async () => ({
      about: "",
      tools: {
        [runner]: tool({
          execute: async (): Promise<unknown> => no(),
          inputSchema: jsonSchema({ type: "object" }),
        }),
      },
    }),
    ready: () => true,
    run: async (name: string) => {
      sent.push(name);
      return {};
    },
  };
  const email: Said = {
    input: {
      tools: [
        {
          arguments: {
            body: "See you at 3.",
            recipient_email: "ada@example.com",
            subject: "Today",
          },
          tool_slug: "GMAIL_SEND_EMAIL",
        },
      ],
    },
    tool: runner,
  };
  const one = await started(server({ asked, dir, plugins, says }));
  const { threads } = one;
  let now = morning;
  t.mock.method(Date, "now", () => now);
  const detail = async (threadId: string) =>
    (await threads.handle({ threadId, type: "thread.get" }))!;
  const send = (threadId: string, text: string) =>
    threads.handle({ threadId, text, type: "thread.send", uploads: [] });
  const decide = (threadId: string, message: Message, choice: string) =>
    threads.handle({
      threadId,
      cardId: message.cards![0]!.id,
      choice,
      messageId: message.id,
      type: "card.decide",
    });
  // Looks at what is due `hours` later, and settles once the model answered
  // `times` and the bot rests.
  const later = async (threadId: string, hours: number, times: number) => {
    now += hours * hour;
    const before = asked.length;
    threads.tick();
    await idle(one);
    assert.equal(asked.length, before + times);
    return detail(threadId);
  };
  // The tools the model was given the last time, by name.
  const given = () =>
    (JSON.parse(asked.at(-1)!) as [unknown, { name: string }[] | undefined])[1]
      ?.map(({ name }) => name)
      .toSorted() ?? [];
  try {
    const ada = await threads.handle({ type: "thread.create" });
    await threads.welcome();
    const bob = await threads.handle(thread("Travel"));
    // Or the model is asked to pick it one.
    await threads.handle({
      threadId: bob.id,
      feature: "icons",
      input: { icon: "plane" },
      name: "set",
      type: "feature",
    });

    // None as soon as there is a bot: Multibot Cloud wakes for its first.
    await later(ada.id, 0, 0);
    assert.equal(await threads.next(now), morning + 4 * hour);

    // Another thread can't suggest, and what it learns is news to this one.
    says.push("Hi.");
    await send(ada.id, "Hello");
    await rested(one, ada.id, 1);
    says.push(
      {
        input: { memories: [{ kind: "about_user", text: "Lives in Ottawa." }] },
        tool: "remember",
      },
      "Noted.",
    );
    await send(bob.id, "I live in Ottawa now");
    await rested(one, bob.id, 1);
    assert.ok(!given().includes("suggest_routine"));
    assert.ok(given().includes("shell"));

    // A check-in that finds nothing says nothing, has only tools that change
    // nothing, and leaves nothing in what the model reads next, which then
    // says again what was new in it.
    const news = "In your other threads you learned";
    const quiet = await detail(ada.id);
    says.push("");
    const after = await later(ada.id, 4, 1);
    assert.deepEqual(after.messages, quiet.messages);
    assert.deepEqual(given(), [
      runner,
      "read_thread",
      "search_memory",
      "suggest_routine",
    ]);
    assert.ok(asked.at(-1)!.includes("Check in:"));
    assert.ok(asked.at(-1)!.includes(news));
    says.push("Fine.");
    await send(ada.id, "How are you?");
    await rested(one, ada.id, 2);
    assert.ok(!asked.at(-1)!.includes("Check in:"));
    assert.ok(asked.at(-1)!.includes(news));

    // Nor does one the user stops.
    now += 4 * hour;
    const stopped = new Promise<void>((done) =>
      says.push((signal) => {
        done();
        return new Promise((_, fail) =>
          signal.addEventListener("abort", () => fail(signal.reason)),
        );
      }),
    );
    threads.tick();
    await stopped;
    assert.ok(asked.at(-1)!.includes("Check in:"));
    await threads.handle({ threadId: ada.id, type: "thread.stop" });
    says.push("Still fine.");
    await send(ada.id, "And now?");
    await rested(one, ada.id, 3);
    assert.ok(!asked.at(-1)!.includes("Check in:"));

    // Not before its next, nor at night.
    await later(ada.id, 1, 0);

    // What it thinks of is a card, and a routine only once the user adds it.
    says.push({
      input: {
        instructions: "Say what is on today.",
        title: "Morning brief",
        triggers: [
          { days: ["monday", "thursday"], kind: "weekly", time: "08:00" },
          { kind: "webhook" },
        ],
      },
      tool: "suggest_routine",
    });
    says.push("");
    const suggested = await later(ada.id, 16, 2);
    const card = suggested.messages.at(-1)!;
    assert.equal(
      (card.cards![0]!.data as SuggestedRoutine).title,
      "Morning brief",
    );
    assert.deepEqual(suggested.routines, []);
    assert.equal(suggested.thread.waiting, 1);
    says.push("");
    await decide(ada.id, card, "add");
    await idle(one);
    const added = await detail(ada.id);
    assert.deepEqual(
      added.routines.map(({ enabled, title, triggers }) => [
        enabled,
        title,
        triggers?.map(({ kind }) => kind),
      ]),
      [[true, "Morning brief", ["schedule", "webhook"]]],
    );
    assert.ok(asked.at(-1)!.includes("how to have its webhook called"));
    await threads.handle({
      threadId: ada.id,
      enabled: false,
      routineId: added.routines[0]!.id,
      type: "routine.enable",
    });
    assert.equal(added.thread.waiting, 0);

    // With drafts off, what the user asks for goes out at once once its
    // review allows it; what a check-in writes still waits for them.
    await threads.handle({
      threadId: ada.id,
      feature: "drafts",
      input: { off: true },
      name: "setOff",
      type: "feature",
    });
    says.push(email, JSON.stringify({ verdict: "allow" }), "Sent.");
    await send(ada.id, "Email Ada");
    await rested(one, ada.id, 5);
    assert.deepEqual(sent, ["GMAIL_SEND_EMAIL"]);
    says.push(email, "");
    const drafted = await later(ada.id, 4, 2);
    assert.equal(sent.length, 1);
    assert.equal(drafted.messages.at(-1)!.cards![0]!.kind, "outgoing");
    await decide(ada.id, drafted.messages.at(-1)!, "discard");

    // An app that signed the user out is told once, and settled once back.
    gmail.status = "needsReconnecting";
    says.push("", "");
    // Past the night, which no check-in is in.
    await later(ada.id, 13, 0);
    const told = await later(ada.id, 12, 1);
    assert.match(told.messages.at(-1)!.text, /^Gmail signed you out\./);
    const again = await later(ada.id, 4, 1);
    assert.equal(again.messages.length, told.messages.length);
    await decide(ada.id, told.messages.at(-1)!, "reconnect");
    assert.equal((await detail(ada.id)).thread.waiting, 1);
    gmail.status = "connected";
    await decide(ada.id, told.messages.at(-1)!, "reconnect");
    assert.equal(
      (await detail(ada.id)).messages.at(-1)!.text,
      "Gmail is connected again.",
    );
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});
