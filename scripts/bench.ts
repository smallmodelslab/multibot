// Times what every thread pays for, on a server of src/runtime/rig.ts whose
// model answers at once: a run, the list of threads, a thread's conversation and a
// server's start. Run it before and after a change that touches them:
//   bun scripts/bench.ts
import { rm } from "node:fs/promises";

import { thread, folder, rested, server, started } from "../src/runtime/rig";

const stats = (times: number[]) => {
  const sorted = times.toSorted((a, b) => a - b);
  const at = (part: number) => sorted[Math.floor((sorted.length - 1) * part)]!;
  return `median ${at(0.5).toFixed(3)} ms, p95 ${at(0.95).toFixed(3)} ms`;
};
const timed = async (times: number, each: (n: number) => Promise<unknown>) => {
  const took: number[] = [];
  for (let n = 0; n < times; n += 1) {
    const began = performance.now();
    await each(n);
    took.push(performance.now() - began);
  }
  return stats(took);
};

const dir = await folder();
try {
  const one = await started(server({ dir }));
  const { threads } = one;
  // Fifty threads, the first with a long conversation.
  const ids: string[] = [];
  for (let n = 0; n < 50; n += 1)
    ids.push((await threads.handle(thread(`Thread ${n}`))).id);
  const run = async (threadId: string, n: number) => {
    await threads.handle({
      threadId,
      text: `Message ${n}`,
      type: "thread.send",
      uploads: [],
    });
    await rested(one, threadId, n + 1);
  };
  for (let n = 0; n < 20; n += 1) await run(ids[0]!, n);
  console.log(
    `a run, send to reply: ${await timed(300, (n) => run(ids[0]!, n + 20))}`,
  );
  for (const id of ids.slice(1))
    for (let n = 0; n < 3; n += 1) await run(id, n);
  console.log(
    `threads.list, 50 threads: ${await timed(2000, () => threads.handle({ type: "threads.list" }))}`,
  );
  console.log(
    `thread.get, 640 messages: ${await timed(500, () => threads.handle({ threadId: ids[0]!, type: "thread.get" }))}`,
  );
  await threads.close();
  console.log(
    `a server's start, 50 threads: ${await timed(30, async () => {
      const again = await started(server({ dir }));
      await again.threads.close();
    })}`,
  );
} finally {
  await rm(dir, { force: true, recursive: true });
}
