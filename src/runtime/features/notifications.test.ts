import assert from "node:assert/strict";
import { test } from "node:test";

import type { Thread } from "@wrkrsh/multibots-runtime";
import {
  seenOf,
  type NotificationsCommands,
} from "../../shared/features/notifications";
import { pair, until, askFeature, thread, rested } from "../rig";

// Apart, one server has the bot turn its notifications off while the other
// is told how far the user has seen it: together, both keep both.
test("a bot turns its notifications off, and servers keep it with what was seen", async () => {
  const { one, two, close, link } = await pair(() => ({
    says: [
      { input: { on: false }, tool: "set_notifications" },
      // Its review (./approvals.ts).
      JSON.stringify({ verdict: "allow" }),
      "Off.",
    ],
  }));
  const ask = askFeature<NotificationsCommands>("notifications");
  try {
    const { id } = (await one.threads.handle(thread("Ada"))) as Thread;
    link.on = false;
    await one.threads.handle({
      threadId: id,
      text: "Stop notifying me",
      type: "thread.send",
      uploads: [],
    });
    await rested(one, id, 1);
    const seen = { [id]: { at: 1, id: "a message" } };
    await ask(two)("see", seen);
    link.on = true;
    await one.replica.meet("two");
    await two.replica.meet("one");
    const both = async () =>
      Promise.all([ask(one)("get", null), ask(two)("get", null)]);
    await until(async () =>
      (await both()).every((each) => each[id]?.seen && each[id].on === false),
    );
    for (const kept of await both()) {
      assert.equal(kept[id]?.on, false);
      assert.deepEqual(seenOf(kept), seen);
    }
  } finally {
    await close();
  }
});
