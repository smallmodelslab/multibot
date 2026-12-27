import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { test } from "node:test";

import { folder, idle, server, started, thread } from "./rig";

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
