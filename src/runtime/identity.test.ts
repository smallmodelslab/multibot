import assert from "node:assert/strict";
import { mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { test } from "node:test";

import { memory } from "./features/memory";
import {
  folder,
  idle,
  rested,
  server,
  started,
  thread,
  type Server,
} from "./rig";
import { makeWebhook } from "./webhook";

test("a deletion interrupted before or after its marker never leaves half a thread", async () => {
  const dir = await folder();
  const one = server({ dir, features: [] });
  try {
    await one.replica.load();
    const id = "research";
    await one.replica.write(id, "bot.json", () => ({ data: { id } }));
    const file = join(dir, id, "bot.json");
    const copy = (await one.replica.copy(id, "bot.json"))!;
    const blocked = join(dir, id, ".versions.json.tmp");
    await mkdir(blocked);
    await assert.rejects(one.replica.delete(id));
    assert.equal(one.replica.deleted(id), false);
    assert.deepEqual(JSON.parse(await readFile(file, "utf8")), { id });
    await rm(blocked, { recursive: true });
    await one.replica.delete(id);
    // Contents left by an interruption after recording the deletion,
    // plus a copy a computer that was away still holds.
    await writeFile(file, JSON.stringify({ id }));
    const next = server({ dir, features: [] });
    await next.replica.load();
    await next.replica.apply(copy);
    assert.equal(next.replica.deleted(id), true);
    assert.deepEqual(await readdir(join(dir, id)), [".versions.json"]);
  } finally {
    await rm(dir, { force: true, recursive: true });
  }
});

test("an older computer keeps webhook URLs for routines that arrive later", async () => {
  const dir = await folder();
  const one = await started(server({ dir, features: [] }));
  try {
    const { id: threadId } = await one.threads.handle(thread("Research"));
    const legacy = join(dir, "webhooks.json");
    const saved = { first: makeWebhook(), late: makeWebhook() };
    const newer = makeWebhook();
    await writeFile(legacy, JSON.stringify(saved));
    let at = Date.now() + 60_000;
    const send = (path: string, data: unknown) =>
      one.replica.apply({
        threadId,
        path,
        data: Buffer.from(JSON.stringify(data)).toString("base64"),
        v: [++at, "two"],
      });
    await send("webhooks.sealed", { first: newer });
    const routine = (id: string) => ({
      id,
      title: id,
      instructions: "Tell me.",
      schedule: { kind: "webhook" },
      enabled: true,
      nextRunAt: null,
    });
    await send("routines.json", [routine("first")]);
    // An unrelated computer that failed to answer can't hold these up.
    await one.replica.catchUp("away");
    assert.equal(one.replica.caughtUp(), false);
    await one.threads.adopt(legacy);
    assert.deepEqual(JSON.parse(await readFile(legacy, "utf8")), {
      late: saved.late,
    });
    await send("routines.json", [routine("first"), routine("late")]);
    one.threads.tick();
    await one.threads.exclusive("shared", async () => {});
    assert.deepEqual(
      JSON.parse(
        await readFile(join(dir, threadId, "webhooks.sealed"), "utf8"),
      ),
      { first: newer, late: saved.late },
    );
    await assert.rejects(readFile(legacy), { code: "ENOENT" });
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

// Two computers upgrading apart, with an old copy of each bot.
const upgrading = async (names = ["Ada", "Bob"]) => {
  const dirs = [await folder(), await folder()];
  const all = new Map<string, Server>();
  let online = false;
  for (const [i, hostId] of ["one", "two"].entries()) {
    const dir = dirs[i]!;
    for (const [at, id] of names.entries()) {
      const createdAt = at + 1;
      const pinnedAt = i ? Date.now() + 60_000 : null;
      const bot = {
        id,
        name: id,
        createdAt,
        hue: 30,
        instructions: "",
        pinnedAt,
      };
      await mkdir(join(dir, id));
      await writeFile(join(dir, id, "bot.json"), JSON.stringify(bot));
      await writeFile(
        join(dir, id, ".versions.json"),
        JSON.stringify({
          "bot.json": { mtime: 1, size: 1, v: [pinnedAt ?? createdAt, hostId] },
        }),
      );
    }
    const at = server({
      dir,
      hostId,
      features: [],
      others: () =>
        new Map(online ? [...all].filter(([id]) => id !== hostId) : []),
    });
    at.can.push("multiwork");
    all.set(hostId, at);
  }
  const one = all.get("one")!;
  const two = all.get("two")!;
  const meet = async () => {
    online = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    await one.replica.retry();
    await two.replica.retry();
    for (const { threads } of all.values()) threads.serversChanged();
  };
  const close = async () => {
    for (const { threads } of all.values()) await threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  };
  const apart = () => {
    online = false;
    for (const { threads } of all.values()) threads.serversChanged();
  };
  return { apart, close, meet, one, two };
};

test("a later append on another computer preserves an offline edit and a deletion", async () => {
  const { apart, close, meet, one, two } = await upgrading(["Ada"]);
  try {
    await started(one);
    await started(two);
    const threadId = "Ada";
    const say = async (at: Server, text: string) => {
      await at.threads.handle({
        type: "thread.send",
        threadId,
        text,
        uploads: [],
      });
      await idle(at);
    };
    await say(one, "First");
    await say(one, "Second");
    const words = async (at: Server) =>
      (await at.threads.handle({
        type: "thread.get",
        threadId,
      }))!.messages.filter(({ role }) => role === "user");
    const [first, second] = await words(one);
    await meet();
    apart();
    await one.threads.handle({
      type: "message.edit",
      threadId,
      messageId: first!.id,
      text: "Corrected",
    });
    await one.threads.handle({
      type: "message.delete",
      threadId,
      messageId: second!.id,
    });
    await idle(one);
    await say(two, "Third");
    await meet();
    for (const at of [one, two])
      assert.deepEqual(
        (await words(at)).map(({ text }) => text),
        ["Corrected", "Third"],
      );
  } finally {
    await close();
  }
});

test("offline routine and webhook changes meet without reviving a removed routine", async () => {
  const { apart, close, meet, one, two } = await upgrading(["Ada"]);
  const first = makeWebhook(),
    second = makeWebhook(),
    removed = makeWebhook();
  const keep = async (
    server: Server,
    hooks: { [id: string]: typeof first },
  ) => {
    const routines = Object.keys(hooks).map((id) => ({
      id,
      title: id,
      instructions: "Tell me.",
      schedule: { kind: "webhook" },
      enabled: true,
      nextRunAt: null,
    }));
    await server.replica.write("Ada", "webhooks.sealed", () => ({
      data: hooks,
    }));
    await server.replica.write("Ada", "routines.json", () => ({
      data: routines,
    }));
  };
  try {
    await started(one);
    await started(two);
    await keep(one, { removed });
    await meet();
    apart();
    await keep(one, { first });
    await keep(two, { removed, second });
    await meet();
    for (const server of [one, two]) {
      const read = async (path: string) => {
        const copy = await server.replica.copy("Ada", path);
        return JSON.parse(Buffer.from(copy!.data!, "base64").toString());
      };
      const routines = (await read("routines.json")) as { id: string }[];
      assert.deepEqual(routines.map(({ id }) => id).sort(), [
        "first",
        "second",
      ]);
      assert.deepEqual(await read("webhooks.sealed"), { first, second });
    }
  } finally {
    await close();
  }
});

test("pairing two fresh installs keeps each profile with its thread", async () => {
  const { close, meet, one, two } = await upgrading([]);
  try {
    for (const [server, name] of [
      [one, "Ava"],
      [two, "Bob"],
    ] as const) {
      await started(server);
      await server.threads.welcome();
      await server.threads.handle({
        type: "bot.update",
        name,
        instructions: `Help ${name}.`,
      });
    }
    const names = new Map(
      [one, two].map(({ threads }) => [threads.bot().main, threads.bot().name]),
    );
    await meet();
    for (const at of [one, two]) {
      const { bot, threads } = await at.threads.handle({
        type: "threads.list",
      });
      assert.equal(threads.length, 2);
      assert.equal(bot.name, names.get(bot.main));
      assert.equal(bot.instructions, `Help ${bot.name}.`);
      const other = threads.find(({ id }) => id !== bot.main)!;
      assert.equal(other.title, names.get(other.id));
      assert.equal(other.instructions, `Help ${other.title}.`);
    }
  } finally {
    await close();
  }
});

test("late deletions leave one shared main thread and one Multiwork roster", async () => {
  const { close, meet, one, two } = await upgrading();
  try {
    await one.replica.delete("Bob");
    await two.replica.delete("Ada");
    for (const at of [one, two]) {
      await started(at);
      await at.threads.welcome();
    }
    await meet();
    for (const at of [one, two])
      await at.threads.exclusive("shared", async () => {});
    const main = one.threads.bot().main;
    assert.ok(main && main !== "Ada" && main !== "Bob");
    for (const at of [one, two]) {
      assert.deepEqual(at.replica.ids(), [main]);
      assert.equal(at.threads.bot().main, main);
      assert.equal(at.threads.writer(main), one.threads.writer(main));
    }
    const bots = (
      await Promise.all([one, two].map((at) => at.threads.roster("account")))
    ).flat();
    assert.equal(bots.length, 1);
    assert.equal(bots[0]!.id, main);
    assert.deepEqual(bots[0]!.formerly.sort(), ["Ada", "Bob"]);
    await two.ask({
      type: "thread.send",
      threadId: main,
      text: "Hello",
      uploads: [],
    });
    await rested(one, main, 1);
    await rested(two, main, 1);
  } finally {
    await close();
  }
});

test("a later pin by the old app keeps explicit edits to the bot and its threads", async () => {
  const { close, meet, one, two } = await upgrading();
  try {
    await started(one);
    await one.threads.handle({ type: "bot.update", name: "Ava" });
    await one.threads.handle({
      type: "thread.update",
      threadId: "Bob",
      instructions: "Use metric.",
      title: "Trips",
    });
    await started(two);
    await two.threads.handle({ type: "bot.update", hue: 123 });
    await meet();
    for (const at of [one, two]) {
      const { bot, threads } = await at.threads.handle({
        type: "threads.list",
      });
      const bob = threads.find(({ id }) => id === "Bob")!;
      assert.deepEqual([bot.name, bot.hue], ["Ava", 123]);
      assert.deepEqual([bob.title, bob.instructions], ["Trips", "Use metric."]);
      assert.ok(bob.pinnedAt);
    }
  } finally {
    await close();
  }
});

test("the bots of before are one bot's threads, the same on every server", async () => {
  const dirs = [await folder(), await folder()];
  const all = new Map<string, Server>();
  const before = async (dir: string, id: string, bot: object) => {
    await mkdir(join(dir, id), { recursive: true });
    await writeFile(
      join(dir, id, "bot.json"),
      JSON.stringify({ hue: 30, id, pinnedAt: null, ...bot }),
    );
  };
  for (const dir of dirs) {
    await before(dir, "ada", {
      createdAt: 1,
      instructions: "Plans trips.",
      name: "Ada",
    });
    await before(dir, "bob", {
      accessories: { glasses: "round", hat: "cap" },
      createdAt: 2,
      instructions: "Be brief.",
      name: "Bob",
    });
    await writeFile(
      join(dir, "ada", "memory.json"),
      JSON.stringify([{ at: 1, id: "m", kind: "rule", text: "Go by train." }]),
    );
    await mkdir(join(dir, "shared"), { recursive: true });
    // Moved from there to Ada's own, by a clock that was ahead.
    await writeFile(
      join(dir, "shared", "memory.json"),
      JSON.stringify([{ at: 2, gone: true, id: "m" }]),
    );
  }
  // Two was off when the user picked another primary bot.
  for (const [dir, botId, at] of [
    [dirs[0]!, "bob", 2],
    [dirs[1]!, "ada", 1],
  ] as const) {
    await writeFile(
      join(dir, "shared", "primary.json"),
      JSON.stringify({ botId }),
    );
    await writeFile(
      join(dir, "shared", ".versions.json"),
      JSON.stringify({
        "primary.json": { mtime: at, size: 1, v: [at, "one"] },
      }),
    );
  }
  let online = false;
  for (const [at, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        dir: dirs[at]!,
        features: [memory],
        hostId,
        others: () =>
          new Map(online ? [...all].filter(([id]) => id !== hostId) : []),
      }),
    );
  const [one, two] = [all.get("one")!, all.get("two")!];
  const listed = async (at: Server) => {
    const { bot, threads } = await at.threads.handle({ type: "threads.list" });
    return {
      bot,
      threads: threads.map(({ id, instructions, title }) => [
        id,
        title,
        instructions,
      ]),
    };
  };
  try {
    await started(one);
    await started(two);
    online = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    for (let tries = 0; tries < 200; tries += 1) {
      const kept = await readFile(
        join(dirs[1]!, "shared", "memory.json"),
        "utf8",
      );
      if (kept.includes("Go by train.")) break;
      assert.ok(tries < 199, "What Ada remembered is lost.");
      await new Promise((done) => setTimeout(done, 10));
    }
    // The one they picked last keeps its name and instructions.
    const { bot, threads } = await listed(one);
    assert.deepEqual(
      [bot.main, bot.name, bot.instructions, bot.accessories.hat],
      ["bob", "Bob", "Be brief.", "cap"],
    );
    assert.deepEqual(threads, [
      ["ada", "Ada", "Plans trips."],
      ["bob", null, ""],
    ]);
    assert.deepEqual(await listed(two), { bot, threads });

    await one.threads.handle({ name: "Max", type: "bot.update" });
    await one.threads.handle({
      threadId: "ada",
      title: "Trips",
      type: "thread.update",
    });
    const after = await listed(two);
    assert.equal(after.bot.name, "Max");
    assert.deepEqual(after.threads[0], ["ada", "Trips", "Plans trips."]);
    await two.threads.handle({
      instructions: "Plans short trips.",
      threadId: "ada",
      type: "thread.update",
    });
    assert.deepEqual((await listed(one)).threads[0], [
      "ada",
      "Trips",
      "Plans short trips.",
    ]);
    await assert.rejects(
      one.threads.handle({ threadId: "bob", type: "thread.delete" }),
      /The main thread stays/,
    );
  } finally {
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  }
});

test("a server that was off brings back nothing the user changed or forgot since", async () => {
  const dirs = [await folder(), await folder()];
  const write = async (dir: string, files: { [path: string]: unknown }) => {
    for (const [path, value] of Object.entries(files)) {
      await mkdir(dirname(join(dir, path)), { recursive: true });
      await writeFile(join(dir, path), JSON.stringify(value));
    }
  };
  const bot = { createdAt: 1, hue: 30, id: "ada", instructions: "" };
  const kept = (at: number, ...paths: string[]) =>
    Object.fromEntries(
      paths.map((path) => [path, { mtime: at, size: 1, v: [at, "one"] }]),
    );
  const cat = { ...bot, createdAt: 3, id: "cat" };
  const fact = { kind: "fact", text: "The gate's code is 12." };
  // Two has yet to hear that Ada is Ava now, what she forgot, that the user
  // deleted Bob and picked Cat as their primary bot, whose bot she is no more.
  await write(dirs[0]!, {
    "ada/.versions.json": kept(5, "bot.json", "memory.json"),
    "ada/bot.json": { ...bot, instructions: "Be brief.", name: "Ava" },
    "ada/memory.json": [
      { at: 5, gone: true, id: "code" },
      { at: 5, id: "train", kind: "rule", text: "Go by train." },
    ],
    "cat/.versions.json": kept(5, "bot.json"),
    "cat/bot.json": { ...cat, name: "Cat" },
    "shared/.versions.json": kept(5, "memory.json", "primary.json"),
    "shared/memory.json": [{ at: 5, gone: true, id: "bob" }],
    "shared/primary.json": { botId: "cat" },
  });
  await write(dirs[1]!, {
    "ada/.versions.json": kept(2, "bot.json", "memory.json"),
    "ada/bot.json": { ...bot, name: "Ada" },
    "ada/memory.json": [
      { ...fact, at: 2, id: "code" },
      { at: 2, id: "train", kind: "rule", text: "Go by bus." },
    ],
    "bob/bot.json": { ...bot, createdAt: 2, id: "bob", name: "Bob" },
    "bob/memory.json": [{ ...fact, at: 2, id: "his" }],
  });
  const all = new Map<string, Server>();
  let online = false;
  for (const [index, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        dir: dirs[index]!,
        features: [memory],
        hostId,
        others: () =>
          new Map(online ? [...all].filter(([id]) => id !== hostId) : []),
      }),
    );
  const [one, two] = [all.get("one")!, all.get("two")!];
  const remembered = (dir: string) =>
    readFile(join(dir, "shared", "memory.json"), "utf8").catch(() => "");
  try {
    await started(one);
    await started(two);
    for (let tries = 0; ; tries += 1) {
      const [changed, before] = await Promise.all(dirs.map(remembered));
      if (changed!.includes("code") && before!.includes("his")) break;
      assert.ok(tries < 200, "What the bots remembered isn't shared.");
      await new Promise((done) => setTimeout(done, 10));
    }
    online = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    for (const { threads } of all.values()) {
      const { bot: now, threads: its } = await threads.handle({
        type: "threads.list",
      });
      const ada = its.find(({ id }) => id === "ada")!;
      assert.deepEqual(
        [now.name, ada.title, ada.instructions],
        ["Cat", "Ava", "Be brief."],
      );
    }
    for (const dir of dirs) {
      const kept = await remembered(dir);
      assert.ok(!kept.includes("gate") && !kept.includes("bus"), kept);
    }
  } finally {
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  }
});
