import assert from "node:assert/strict";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";

import { memory } from "./features/memory";
import { folder, server, started, type Server } from "./rig";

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
    await writeFile(
      join(dir, "shared", "primary.json"),
      JSON.stringify({ botId: "bob" }),
    );
  }
  for (const [at, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        dir: dirs[at]!,
        features: [memory],
        hostId,
        others: () => new Map([...all].filter(([id]) => id !== hostId)),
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
    // The one they had as their primary bot keeps its name and instructions.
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
