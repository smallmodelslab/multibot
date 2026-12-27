import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { folder, idle, server, started, thread } from "./rig";

test("a wake waits for a model and a linked computer sends the pending reply after a handoff", async () => {
  const dirs = [await folder(), await folder()];
  const asked: string[] = [];
  const sent: string[] = [];
  let ready = false;
  let linked = true;
  let together = false;
  const one = server({
    dir: dirs[0]!,
    asked,
    ready: () => ready,
    others: (): Map<string, typeof one> =>
      new Map(together ? [["two", two]] : []),
    multiwork: { answers: (account) => linked && account === "account" },
    says: [
      "Chat works.",
      async () => {
        linked = false;
        one.can.splice(one.can.indexOf("multiwork"), 1);
        return "The answer";
      },
    ],
  });
  const two = server({
    dir: dirs[1]!,
    hostId: "two",
    others: () => new Map(together ? [["one", one]] : []),
    multiwork: {
      answers: (account) => account === "account",
      answer: async (_thread, id, account, text) => {
        sent.push([id, account, text].join(" "));
        return "mail-1";
      },
    },
  });
  one.can.push("multiwork");
  two.can.push("multiwork");
  try {
    await started(one);
    const { id: threadId } = await one.threads.handle(thread("Research"));
    await one.threads.handle({
      type: "thread.update",
      threadId,
      runsOn: { id: "one", name: "One" },
    });
    await one.threads.wakeFromMultiwork(threadId, "w1", "account", "Hi");
    await idle(one);
    assert.equal(asked.length, 0);
    const waiting = await one.threads.handle({ type: "thread.get", threadId });
    assert.match(
      waiting!.thread.working!,
      /Waiting for Multiwork and a model on One/,
    );
    assert.deepEqual(waiting!.messages, []);
    linked = false;
    one.can.splice(one.can.indexOf("multiwork"), 1);
    await one.threads.handle({
      type: "thread.send",
      threadId,
      text: "A chat while the link is down",
      uploads: [],
    });
    ready = true;
    await one.threads.handle({
      type: "thread.send",
      threadId,
      text: "And a clarification",
      uploads: [],
    });
    await idle(one);
    const chatting = await one.threads.handle({ type: "thread.get", threadId });
    assert.equal(chatting!.messages.at(-1)?.text, "Chat works.");
    assert.equal(asked.length, 1);
    assert.match(
      asked[0]!,
      /A chat while the link is down[\s\S]*And a clarification/,
    );
    linked = true;
    one.can.push("multiwork");
    one.threads.tick();
    await one.threads.exclusive(threadId, async () => {});
    await idle(one);
    assert.equal(asked.length, 2);
    await started(two);
    together = true;
    await two.replica.meet("one");
    await one.replica.meet("two");
    await two.replica.retry();
    two.threads.tick();
    await two.threads.exclusive(threadId, async () => {});
    await one.replica.retry();
    assert.deepEqual(sent, ["w1 account The answer"]);
  } finally {
    await Promise.all([one.threads.close(), two.threads.close()]);
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  }
});

test("a request from Multiwork the user stops is answered that it stopped", async () => {
  const dir = await folder();
  const answered: string[] = [];
  let reading = () => {};
  const read = new Promise<void>((done) => (reading = done));
  const one = await started(
    server({
      dir,
      multiwork: {
        answer: async (_threadId, _wakeId, _account, text) => {
          answered.push(text);
          return "mail-1";
        },
        answers: () => true,
      },
      // It reads until it is stopped.
      says: [
        (signal) => {
          reading();
          return new Promise((_, fail) =>
            signal.addEventListener("abort", () => fail(signal.reason)),
          );
        },
      ],
    }),
  );
  try {
    const { id: threadId } = await one.threads.handle(thread("Ada"));
    await one.threads.wakeFromMultiwork(
      threadId,
      "w1",
      "ada@example.com",
      "Hi",
    );
    await read;
    await one.threads.handle({ threadId, type: "thread.stop" });
    await idle(one);
    for (let tries = 0; !answered.length && tries < 200; tries += 1)
      await new Promise((wait) => setTimeout(wait, 10));
    assert.deepEqual(answered, ["You stopped me before I answered this."]);
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});
