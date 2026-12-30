import assert from "node:assert/strict";
import { test } from "node:test";

import { idle, pair, thread, type Said } from "../rig";

test("each named thread gets an icon of its own, unless the user picks it", async (t) => {
  const asked: string[] = [];
  const says: Said[] = [];
  // The one that writes a thread may have no model.
  const { close, one, two } = await pair((_, index) => ({
    asked,
    ready: () => index === 0,
    says,
  }));
  let now = Date.UTC(2026, 11, 10, 9, 30);
  t.mock.method(Date, "now", () => now);
  const pick = (threadId: string, icon: string) =>
    two.threads.handle({
      threadId,
      feature: "icons",
      input: { icon },
      name: "set",
      type: "feature",
    });
  const icons = async () => {
    for (const each of [one, two]) each.threads.tick();
    await idle(one);
    await idle(two);
    return Object.fromEntries(
      one.threads.list().map(({ icon, title }) => [title, icon]),
    );
  };
  try {
    await one.threads.handle({ type: "thread.create" });
    await one.threads.welcome();
    for (const title of ["Trip to Rome", "Taxes", "Old"])
      await one.ask(thread(title));
    const { id: kitchen } = (await one.ask(thread("Kitchen"))) as {
      id: string;
    };
    await one.ask({
      threadId: kitchen,
      runsOn: { id: "two", name: "two" },
      type: "thread.update",
    });
    assert.equal(one.threads.writer(kitchen), "two");
    // Not yet what it is for.
    await one.ask({ type: "thread.create" });

    // While the model thinks, the user picks one for a thread and deletes
    // another: the rest still get theirs, and none twice.
    says.push(async () => {
      await pick(kitchen, "plane");
      const old = one.threads.list().find(({ title }) => title === "Old")!;
      await one.ask({ threadId: old.id, type: "thread.delete" });
      return "3: star\n1: plane\n2: landmark\n4: hammer";
    });
    const picked = { Kitchen: "plane", null: undefined, Taxes: "landmark" };
    assert.deepEqual(await icons(), { ...picked, "Trip to Rome": undefined });
    assert.equal(asked.length, 1);

    // What is taken isn't offered, nor given once the user picks it meanwhile:
    // it is asked again, but not at once, after a restart too.
    says.push(async () => {
      await pick(kitchen, "luggage");
      return "1: luggage";
    }, "1: plane");
    picked.Kitchen = "luggage";
    assert.deepEqual(await icons(), { ...picked, "Trip to Rome": undefined });
    assert.ok(!/[ ,]landmark,/.test(asked.at(-1)!));
    await icons();
    assert.equal(asked.length, 2);
    now += 60 * 60_000;
    assert.deepEqual(await icons(), { ...picked, "Trip to Rome": "plane" });
    await icons();
    assert.equal(asked.length, 3);
  } finally {
    await close();
  }
});
