import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { folder, idle, server, started } from "../rig";

test("each named thread gets an icon of its own, unless the user picks it", async (t) => {
  const dir = await folder();
  const asked: string[] = [];
  const says: string[] = [];
  const one = await started(server({ asked, dir, says }));
  const { threads } = one;
  let now = Date.UTC(2026, 11, 10, 9, 30);
  t.mock.method(Date, "now", () => now);
  const start = (title?: string) =>
    threads.handle({ title, type: "thread.create" });
  const icons = async () => {
    threads.tick();
    await idle(one);
    return Object.fromEntries(
      threads.list().map(({ icon, title }) => [title, icon]),
    );
  };
  try {
    await start();
    await threads.welcome();
    await start("Trip to Rome");
    await start("Taxes");
    const mine = await start("Kitchen");
    await threads.handle({
      threadId: mine.id,
      icon: "hammer",
      type: "thread.update",
    });
    // Not yet what it is for.
    await start();

    // One no thread may have, or that another has, is asked about again.
    says.push("1: plane\n2: hammer", "1: hammer", "1: landmark");
    const picked = { Kitchen: "hammer", null: undefined };
    assert.deepEqual(await icons(), {
      ...picked,
      Taxes: undefined,
      "Trip to Rome": "plane",
    });
    assert.ok(!/[ ,]hammer,/.test(asked.at(-1)!));
    await icons();
    assert.equal(asked.length, 2);
    // Nothing came of that, so not at once.
    await icons();
    assert.equal(asked.length, 2);
    now += 60 * 60_000;
    assert.deepEqual(await icons(), {
      ...picked,
      Taxes: "landmark",
      "Trip to Rome": "plane",
    });
    await icons();
    assert.equal(asked.length, 3);
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});
