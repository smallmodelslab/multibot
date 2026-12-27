import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { inboxName, linkedName } from "./multiwork";
import { folder, idle, server, started, thread } from "./rig";

test("an unopened request keeps its account past the redelivery window", async () => {
  const dir = await folder();
  const real = Date.now;
  const sent: string[] = [];
  let ready = false;
  const one = await started(
    server({
      dir,
      ready: () => ready,
      multiwork: {
        answers: (id) => id === "account",
        answer: async (_, id, account, text) => {
          sent.push([id, account, text].join(" "));
          return id;
        },
      },
      says: ["First", "Second"],
    }),
  );
  one.can.push(linkedName, inboxName("account"));
  try {
    const { id } = await one.threads.handle(thread("Research"));
    Date.now = () => real() - 31 * 24 * 3_600_000;
    await one.threads.wakeFromMultiwork(id, "w1", "account", "Old request");
    Date.now = real;
    await one.threads.wakeFromMultiwork(id, "w2", "account", "New request");
    ready = true;
    one.threads.tick();
    await one.threads.exclusive(id, async () => {});
    await idle(one);
    await one.threads.exclusive(id, async () => {});
    assert.deepEqual(sent, ["w1 account First", "w2 account Second"]);
  } finally {
    Date.now = real;
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("a new link can take its own requests while the previous account waits", async () => {
  const dir = await folder();
  const sent: string[] = [];
  let linked = "original";
  let ready = false;
  const one = await started(
    server({
      dir,
      ready: () => ready,
      multiwork: {
        answers: (account) => account === linked,
        answer: async (_, id, account, text) => {
          sent.push([id, account, text].join(" "));
          return id;
        },
      },
      says: ["Reply to B", "Reply to A"],
    }),
  );
  const link = (user: string) => {
    one.can.splice(one.can.indexOf(inboxName(linked)), 1, inboxName(user));
    linked = user;
    one.threads.serversChanged();
  };
  one.can.push(linkedName, inboxName(linked));
  try {
    const { id } = await one.threads.handle(thread("Research"));
    await one.threads.wakeFromMultiwork(id, "a", linked, "Original request");
    ready = true;
    link("second");
    await one.threads.wakeFromMultiwork(id, "b", linked, "Next request");
    await idle(one);
    assert.deepEqual(sent, ["b second Reply to B"]);
    const waiting = await one.threads.handle({
      type: "thread.get",
      threadId: id,
    });
    assert.match(
      waiting!.thread.working!,
      /Multiwork account that sent this request/,
    );
    link("original");
    one.threads.tick();
    await one.threads.exclusive(id, async () => {});
    await idle(one);
    assert.deepEqual(sent, ["b second Reply to B", "a original Reply to A"]);
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("a wake waits for a model and a linked computer sends the pending reply after a handoff", async () => {
  const dirs = [await folder(), await folder()];
  const asked: string[] = [];
  const sent: string[] = [];
  let ready = false;
  let linked = true;
  let secondAccount = "other";
  const unlink = () => {
    linked = false;
    one.can.splice(one.can.indexOf(linkedName), 2);
  };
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
        unlink();
        return "The answer";
      },
    ],
  });
  const two = server({
    dir: dirs[1]!,
    hostId: "two",
    others: () => new Map(together ? [["one", one]] : []),
    multiwork: {
      answers: (account) => account === secondAccount,
      answer: async (_thread, id, account, text) => {
        sent.push([id, account, text].join(" "));
        return "mail-1";
      },
    },
  });
  one.can.push(linkedName, inboxName("account"));
  two.can.push(linkedName, inboxName(secondAccount));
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
    assert.match(waiting!.thread.working!, /Waiting for a model on One/);
    assert.deepEqual(waiting!.messages, []);
    unlink();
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
    one.can.push(linkedName, inboxName("account"));
    one.threads.tick();
    await one.threads.exclusive(threadId, async () => {});
    await idle(one);
    assert.equal(asked.length, 2);
    await started(two);
    together = true;
    await two.replica.meet("one");
    await one.replica.meet("two");
    await two.replica.retry();
    // A link belonging to someone else must not take ownership from the pin.
    assert.equal(one.threads.writer(threadId), "one");
    assert.equal(two.threads.writer(threadId), "one");
    two.can.splice(two.can.indexOf(inboxName(secondAccount)), 1);
    secondAccount = "account";
    two.can.push(inboxName(secondAccount));
    assert.equal(one.threads.writer(threadId), "two");
    assert.equal(two.threads.writer(threadId), "two");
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
  one.can.push(linkedName, inboxName("ada@example.com"));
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
