import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import {
  draftRouting,
  inboxName,
  linkedName,
  Multiwork,
  RejectedWake,
} from "./multiwork";
import { serverCapabilities } from "./features/index";
import { folder, idle, pair, server, started, thread, until } from "./rig";
import { newHook } from "./webhook";

const day = 24 * 3_600_000;
const refusal = "That wake isn't this bot's, or is too old to answer.";
const refused = {
  result: { content: [{ type: "text", text: refusal }], isError: true },
};

// Use the real MCP client without linking a computer or opening the relay.
const client = () => {
  const link = new Multiwork("unused", {
    computerName: "One",
    servers: () => [],
    onChange: () => {},
    openUrl: () => {},
  });
  link["saved"] = {
    email: "ada@example.com",
    key: "key",
    published: true,
    url: "https://multiwork.invalid",
    user: "account",
  };
  return link;
};

const imessage = {
  reads: () => true,
  recipient: async (to: string) => ({ to, chat: null, address: to }),
  state: () => "ready" as const,
};
const draft = {
  tool: "send_imessage",
  input: { to: "sam@example.com", text: "Meet at noon?" },
};

test("a delayed webhook's rejected answer stays in the thread across restart, with its text still waiting", async () => {
  const dir = await folder();
  const real = globalThis.fetch;
  const now = Date.now;
  const link = client();
  const hook = newHook();
  let attempts = 0;
  const make = () => {
    const one = server({
      dir,
      imessage,
      multiwork: {
        answer: link.answer.bind(link),
        answers: link.answers.bind(link),
      },
      says: [draft, "The answer"],
    });
    one.can.push(linkedName, inboxName("account"));
    link.serve({
      hook: () => hook,
      hooks: () => new Map(),
      roster: async () => [],
      wake: one.threads.wakeFromMultiwork.bind(one.threads),
    });
    return started(one);
  };
  let one = await make();
  try {
    globalThis.fetch = (async () => {
      attempts++;
      return Response.json(refused);
    }) as typeof fetch;
    const { id: threadId } = await one.threads.handle(thread("Research"));
    const body = JSON.stringify({
      type: "multiwork.wake",
      version: 1,
      id: "w1",
      botId: threadId,
      createdAt: Date.now() - 31 * day,
      user: { id: "account" },
      kind: "mail",
      mail: { subject: "Plans", text: "When?" },
    });
    const at = String(Math.floor(Date.now() / 1000));
    const signature = createHmac(
      "sha256",
      Buffer.from(hook.secret!.slice(6), "base64"),
    )
      .update(`w1.${at}.${body}`)
      .digest("base64");
    const deliver = () =>
      link["take"](threadId, hook.listen, body, {
        "webhook-id": "w1",
        "webhook-timestamp": at,
        "webhook-signature": `v1,${signature}`,
      });
    await deliver();
    await idle(one);
    assert.ok(
      await until(() =>
        one.threads.list().some(({ last }) => last?.role === "error"),
      ),
    );
    await one.threads.exclusive(threadId, async () => {});
    Date.now = () => now() + 61_000;
    one.threads.tick();
    assert.equal(attempts, 1);
    await one.threads.close();
    one = await make();
    await deliver();
    one.threads.tick();
    await idle(one);
    const detail = await one.threads.handle({ type: "thread.get", threadId });
    assert.equal(attempts, 1);
    assert.equal(detail!.messages.length, 2);
    const [text, error] = detail!.messages;
    assert.equal(error?.role, "error");
    assert.match(error!.text, /Multiwork.*30 days[\s\S]*The answer/);
    assert.equal(text?.draft?.text, draft.input.text);
    assert.equal(text?.draft?.state, "waiting");
    assert.equal(text?.draft?.multiwork, undefined);
    await one.threads.handle({
      type: "draft.decide",
      threadId,
      messageId: text!.id,
      send: false,
    });
    assert.equal(attempts, 1);
  } finally {
    Date.now = now;
    globalThis.fetch = real;
    link.close();
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("an old reply survives a matching RPC error and another wake, and a young refusal retries too", async () => {
  const dir = await folder();
  const real = globalThis.fetch;
  const now = Date.now;
  const link = client();
  const attempts: string[] = [];
  const failures: unknown[] = [];
  let ready = false;
  const one = await started(
    server({
      dir,
      multiwork: {
        answer: link.answer.bind(link),
        answers: link.answers.bind(link),
      },
      onError: (_, error) => failures.push(error),
      ready: () => ready,
      says: ["First", "Second"],
    }),
  );
  one.can.push(linkedName, inboxName("account"));
  try {
    globalThis.fetch = (async (_, init) => {
      const { wake, text } = JSON.parse(String(init?.body)).params.arguments;
      attempts.push(`${wake} ${text}`);
      if (attempts.length === 1)
        return Response.json({ error: { code: -32603, message: refusal } });
      if (attempts.length === 2) return Response.json(refused);
      return Response.json({
        result: {
          content: [{ type: "text", text: JSON.stringify({ mailId: wake }) }],
        },
      });
    }) as typeof fetch;
    const { id: threadId } = await one.threads.handle(thread("Research"));
    Date.now = () => now() - 31 * day;
    await one.threads.wakeFromMultiwork(threadId, "old", "account", "Hi");
    Date.now = now;
    ready = true;
    one.threads.tick();
    assert.ok(await until(() => failures.length === 1));
    await one.threads.wakeFromMultiwork(threadId, "new", "account", "Hi");
    await idle(one);
    assert.ok(await until(() => failures.length === 2));
    one.threads.tick();
    assert.deepEqual(attempts, ["old First", "new Second"]);
    Date.now = () => now() + 61_000;
    one.threads.tick();
    assert.ok(await until(() => attempts.length === 4));
    await one.threads.exclusive(threadId, async () => {});
    one.threads.tick();
    assert.deepEqual(attempts, [
      "old First",
      "new Second",
      "old First",
      "new Second",
    ]);
    const detail = await one.threads.handle({ type: "thread.get", threadId });
    assert.deepEqual(detail!.messages, []);
  } finally {
    Date.now = now;
    globalThis.fetch = real;
    link.close();
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("a draft alone changes writers only once all servers support it", async () => {
  let linked = "one";
  const { all, one, two, close } = await pair((hostId) => ({
    imessage,
    multiwork: { answers: () => linked === hostId },
    says: [
      draft,
      async () => {
        linked = "two";
        return "";
      },
      "Still here.",
    ],
  }));
  const dir = await folder();
  const cloud = server({ dir, hostId: "cloud" });
  one.can.push(linkedName, inboxName("account"));
  try {
    await started(cloud);
    all.set("cloud", { ...cloud, can: serverCapabilities });
    const { id: threadId } = await one.threads.handle(thread("Research"));
    await one.threads.handle({
      type: "thread.update",
      threadId,
      runsOn: { id: "one", name: "One" },
    });
    await one.threads.wakeFromMultiwork(threadId, "w1", "account", "Hi");
    await idle(one);
    one.can.splice(one.can.indexOf(linkedName), 2);
    two.can.push(linkedName, inboxName("account"));
    two.can.splice(two.can.indexOf(draftRouting), 1);
    assert.equal(one.threads.writer(threadId), "one");
    assert.equal(two.threads.writer(threadId), "one");
    await two.ask({
      type: "thread.send",
      threadId,
      text: "Hello?",
      uploads: [],
    });
    await idle(one);
    const detail = await two.threads.handle({ type: "thread.get", threadId });
    assert.equal(detail!.messages.at(-1)?.text, "Still here.");
    two.can.push(draftRouting);
    assert.equal(one.threads.writer(threadId), "two");
    assert.equal(two.threads.writer(threadId), "two");
  } finally {
    await close();
    await cloud.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("an offline draft decision cannot revive a rejected draft-only reply after handoff", async () => {
  const now = Date.now;
  const attempts: string[] = [];
  let linked = "one";
  const { one, two, close, link } = await pair((hostId) => ({
    imessage,
    multiwork: {
      answers: () => linked === hostId,
      answer: async (_, id, _account, text) => {
        attempts.push(`${hostId} ${id} ${text}`);
        throw new RejectedWake(refusal);
      },
    },
    says: [
      draft,
      async () => {
        linked = "two";
        return "";
      },
    ],
  }));
  one.can.push(linkedName, inboxName("account"));
  try {
    const { id: threadId } = await one.threads.handle(thread("Research"));
    await one.threads.handle({
      type: "thread.update",
      threadId,
      runsOn: { id: "one", name: "One" },
    });
    await one.threads.wakeFromMultiwork(
      threadId,
      "old",
      "account",
      "Hi",
      now() - 31 * day,
    );
    await idle(one);
    one.can.splice(one.can.indexOf(linkedName), 2);
    two.can.push(linkedName, inboxName("account"));
    assert.equal(two.threads.writer(threadId), "two");
    // The pin keeps a later decision, unseen by the sender until after
    // its rejection has already handed the thread back to the pin.
    link.on = false;
    const before = await one.threads.handle({ type: "thread.get", threadId });
    Date.now = () => now() + 60_000;
    await one.ask({
      type: "draft.decide",
      threadId,
      messageId: before!.messages[0]!.id,
      send: false,
    });
    Date.now = now;
    link.on = true;
    two.threads.tick();
    assert.ok(
      await until(() =>
        two.threads.list().some(({ last }) => last?.role === "error"),
      ),
    );
    await two.threads.exclusive(threadId, async () => {});
    assert.equal(two.threads.writer(threadId), "one");
    Date.now = () => now() + 61_000;
    await two.replica.meet("one");
    await one.replica.meet("two");
    for (const at of [one, two]) {
      at.threads.tick();
      const detail = await at.threads.handle({ type: "thread.get", threadId });
      assert.equal(detail!.thread.server, "one");
      assert.equal(detail!.messages[0]?.draft?.state, "notSent");
      assert.equal(detail!.messages.at(-1)?.role, "error");
    }
    assert.deepEqual(attempts, [
      "two old Here’s what I wrote for you to send.",
    ]);
  } finally {
    Date.now = now;
    await close();
  }
});

test("a restart after saving the mail ID publishes the drafts without answering the expired wake again", async () => {
  const dir = await folder();
  const sent: string[] = [];
  const make = async () => {
    const one = server({
      dir,
      imessage,
      multiwork: {
        answers: () => true,
        answer: async (_, id) => {
          sent.push(id);
          if (sent.length > 1) throw new RejectedWake(refusal);
          return "mail-1";
        },
        showDrafts: async (_, mail) => {
          sent.push(mail);
        },
      },
      says: [draft, "The answer"],
    });
    one.can.push(linkedName, inboxName("account"));
    return started(one);
  };
  let one = await make();
  try {
    const { id: threadId } = await one.threads.handle(thread("Research"));
    // Stop between the conversation write and the run state write.
    let stopped: Promise<void> | undefined;
    one.heard.add(() => {
      if (one.threads.list().some(({ last }) => last?.draft?.multiwork?.mail))
        stopped ??= one.threads.close();
    });
    await one.threads.wakeFromMultiwork(
      threadId,
      "old",
      "account",
      "Hi",
      Date.now() - 31 * day,
    );
    assert.ok(await until(() => !!stopped));
    await stopped;
    one = await make();
    one.threads.tick();
    assert.ok(await until(() => sent.includes("mail-1")));
    await one.threads.exclusive(threadId, async () => {});
    one.threads.tick();
    const detail = await one.threads.handle({ type: "thread.get", threadId });
    assert.deepEqual(sent, ["old", "mail-1"]);
    assert.equal(detail!.messages.length, 1);
    assert.equal(detail!.messages[0]?.draft?.multiwork?.mail, "mail-1");
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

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
    imessage,
    ready: () => ready,
    others: (): Map<string, typeof one> =>
      new Map(together ? [["two", two]] : []),
    multiwork: { answers: (account) => linked && account === "account" },
    says: [
      "Chat works.",
      draft,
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
      showDrafts: async (_, mail, account, drafts) => {
        sent.push([mail, account, ...drafts.map(({ text }) => text)].join(" "));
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
    // Multiwork may still take it after 30 days, before its daily sweep.
    await one.threads.wakeFromMultiwork(
      threadId,
      "w1",
      "account",
      "Hi",
      Date.now() - 30.5 * day,
    );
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
    assert.equal(asked.length, 3);
    await started(two);
    together = true;
    await two.replica.meet("one");
    await one.replica.meet("two");
    await two.replica.retry();
    // A link belonging to someone else must not take ownership from the pin.
    assert.equal(one.threads.writer(threadId), "one");
    assert.equal(two.threads.writer(threadId), "one");
    // An older pin still agrees to hand over an explicit reply.
    one.can.splice(one.can.indexOf(draftRouting), 1);
    two.can.splice(two.can.indexOf(inboxName(secondAccount)), 1);
    secondAccount = "account";
    two.can.push(inboxName(secondAccount));
    assert.equal(one.threads.writer(threadId), "two");
    assert.equal(two.threads.writer(threadId), "two");
    one.can.push(draftRouting);
    two.threads.tick();
    assert.ok(await until(() => sent.length === 2));
    await two.threads.exclusive(threadId, async () => {});
    await one.replica.retry();
    assert.deepEqual(sent, [
      "w1 account The answer",
      "mail-1 account Meet at noon?",
    ]);
    assert.equal(one.threads.writer(threadId), "one");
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
