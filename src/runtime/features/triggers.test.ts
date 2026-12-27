import assert from "node:assert/strict";
import { readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { after, before, test } from "node:test";
import type { ToolSet } from "ai";
import { z } from "zod";

import {
  routineLimits,
  type Routine,
  type RoutineRun,
  type ThreadDetail,
} from "@wrkrsh/multibots-runtime";
import { defineFeature, defineTrigger, type FeatureHost } from "../features";
import {
  thread,
  folder,
  idle,
  noPlugins,
  rested,
  server,
  started,
  type Said,
  type Server,
} from "../rig";
import { triggers } from "./triggers";

// What starts a routine, on servers of ../rig.ts.

const minute = 60_000;
const weekdays = [
  "sunday",
  "monday",
  "tuesday",
  "wednesday",
  "thursday",
  "friday",
  "saturday",
] as const;
const real = Date.now;
let ahead = 0;
before(() => {
  Date.now = () => real() + ahead;
});
after(() => {
  Date.now = real;
});

// What a thread's details show once `when` holds of them.
const seen = async (
  { threads }: Server,
  threadId: string,
  when: (detail: ThreadDetail) => boolean,
) => {
  for (let tries = 0; ; tries += 1) {
    const detail = (await threads.handle({ threadId, type: "thread.get" }))!;
    if (when(detail)) return detail;
    if (tries > 500)
      throw new Error(
        `It never was so: ${JSON.stringify([detail.routines, detail.runs, detail.messages])}`,
      );
    await new Promise((wait) => setTimeout(wait, 10));
  }
};

const set = (input: unknown): Said => ({ input, tool: "set_routine" });
const say = ({ threads }: Server, threadId: string) =>
  threads.handle({
    threadId,
    text: "Set it",
    type: "thread.send",
    uploads: [],
  });
const runsOf = ({ routines, runs = {} }: ThreadDetail) =>
  runs[routines[0]!.id] ?? [];
const came = (runs: RoutineRun[]) =>
  runs.map(({ by, endedAt, error }) => [
    by,
    error ?? (endedAt === undefined ? "Running" : "Succeeded"),
  ]);

test(
  "a routine runs when a page it watches changes, not for what was there",
  { timeout: 30_000 },
  async () => {
    let price = "20";
    let up = true;
    const page = createServer((_request, response) => {
      response.writeHead(up ? 200 : 503, { "content-type": "text/html" });
      response.end(
        `<head><title>Shop</title><script>let a = 1 < 2</script></head><p>Viewed ${Math.random()}</p><b class="price"><svg><path d="M0 0"/></svg>$${price} &amp; up</b>`,
      );
    });
    await new Promise<void>((done) => page.listen(0, "127.0.0.1", done));
    const url = `http://127.0.0.1:${(page.address() as AddressInfo).port}/`;
    const dir = await folder();
    const asked: string[] = [];
    const says: Said[] = [
      set({
        instructions: "Tell me the new price.",
        title: "Price",
        triggers: [
          {
            // Three days off, so the hours this test moves through never
            // reach it.
            days: [weekdays[(new Date().getDay() + 3) % 7]!],
            kind: "weekly",
            time: "08:00",
          },
          {
            kind: "watch",
            spec: {
              source: { kind: "page", selector: ".price", url },
              what: "a price change in the shop",
            },
          },
        ],
      }),
    ];
    const one = await started(
      server({ asked, dir, features: [triggers], says }),
    );
    const { threads } = one;
    // Every look there is in a quarter of an hour.
    const look = async () => {
      ahead += 15 * minute;
      threads.tick();
      await idle(one);
    };
    try {
      const { id: threadId } = await threads.handle(thread("Ada"));
      await say(one, threadId);
      const [routine] = (await rested(one, threadId, 1)).routines;
      assert.ok(
        asked.some((each) => each.includes("it found 1, which count as seen")),
      );
      assert.deepEqual(
        routine!.triggers?.map((trigger) =>
          trigger.kind === "event" ? trigger.words : trigger.kind,
        ),
        ["schedule", "A price change in the shop, checked every 15 min"],
      );
      // A server of before several triggers goes by its time.
      assert.equal(routine!.schedule.kind, "weekly");

      await look();
      await look();
      let detail = await seen(one, threadId, () => true);
      assert.deepEqual(came(runsOf(detail)), []);

      price = "18";
      await look();
      detail = await seen(one, threadId, ({ thread }) => !thread.working);
      assert.deepEqual(came(runsOf(detail)), [["event", "Succeeded"]]);
      const read = asked.at(-1)!;
      assert.ok(read.includes("Tell me the new price."));
      assert.ok(read.includes("$18 & up"));
      assert.ok(read.includes("$20 & up"));
      await look();
      assert.equal(runsOf(await seen(one, threadId, () => true)).length, 1);

      // What changed while it was paused is seen once it goes on.
      const enable = (enabled: boolean) =>
        threads.handle({
          threadId,
          enabled,
          routineId: routine!.id,
          type: "routine.enable",
        });
      await enable(false);
      await look();
      price = "20";
      await look();
      await enable(true);
      await look();
      await look();
      assert.equal(runsOf(await seen(one, threadId, () => true)).length, 1);
      // The same change as the one before is another.
      price = "18";
      await look();
      detail = await seen(one, threadId, ({ thread }) => !thread.working);
      assert.equal(runsOf(detail).length, 2);
      await look();

      // One that can't be checked says so once.
      up = false;
      for (let tries = 0; tries < 5; tries += 1) await look();
      detail = await seen(one, threadId, () => true);
      assert.deepEqual(came(runsOf(detail)), [
        [
          "event",
          "Checking for a price change in the shop fails: The page answered with 503.",
        ],
        ["event", "Succeeded"],
        ["event", "Succeeded"],
      ]);
      up = true;

      // The user runs it now, and deletes it.
      const ask = (name: "test" | "delete") =>
        threads.handle({
          threadId,
          feature: "triggers",
          input: { routineId: routine!.id },
          name,
          type: "feature",
        });
      await ask("test");
      detail = await seen(one, threadId, (now) =>
        Boolean(runsOf(now)[0]?.endedAt),
      );
      assert.equal(runsOf(detail)[0]!.by, "test");
      assert.ok(asked.at(-1)!.includes("The user tests your routine"));
      await ask("delete");
      assert.deepEqual((await seen(one, threadId, () => true)).routines, []);
    } finally {
      await threads.close();
      page.close();
      await rm(dir, { force: true, recursive: true });
    }
  },
);

test("a routine watches what a command prints and what a tool answers", async () => {
  // Two with one id, which count as one.
  let rows = [
    { at: 1, id: 1, status: "open" },
    { at: 1, id: 1, status: "new" },
  ];
  let issues = [{ key: "A-1", title: "One" }];
  const dir = await folder();
  const asked: string[] = [];
  const says: Said[] = [
    set({
      instructions: "Say what changed.",
      title: "Rows",
      triggers: [
        {
          kind: "watch",
          spec: {
            fields: ["status"],
            items: "data.rows",
            source: { command: "rows", kind: "command" },
            what: "changed rows",
          },
        },
        {
          kind: "watch",
          spec: {
            id: "key",
            source: { input: {}, kind: "tool", name: "list_issues" },
            what: "new issues",
          },
          where: [{ field: "change", is: "is", values: ["new"] }],
        },
      ],
    }),
  ];
  const one = await started(
    server({
      asked,
      dir,
      features: [triggers],
      says,
      shell: async () => ({
        exitCode: 0,
        output: JSON.stringify({ data: { rows } }),
      }),
      plugins: {
        ...noPlugins,
        forBots: async () => ({
          about: "",
          tools: {
            list_issues: {
              description: "Lists issues.",
              execute: async () => ({
                content: [{ text: JSON.stringify(issues), type: "text" }],
              }),
              inputSchema: z.object({}),
            },
          },
        }),
      },
    }),
  );
  const { threads } = one;
  const look = async () => {
    ahead += 10 * minute;
    threads.tick();
    await idle(one);
  };
  try {
    const { id: threadId } = await threads.handle(thread("Ada"));
    await say(one, threadId);
    await rested(one, threadId, 1);
    // Neither a field that doesn't count nor a change that isn't asked for.
    rows = rows.map((row) => ({ ...row, at: 2 })).reverse();
    issues = [{ key: "A-1", title: "One, renamed" }];
    await look();
    assert.deepEqual(runsOf(await seen(one, threadId, () => true)), []);

    rows = [{ at: 3, id: 1, status: "won" }];
    await look();
    assert.ok(asked.at(-1)!.includes("won"));
    // One gone from a list that tells its items apart is no change.
    issues = [{ key: "A-2", title: "Two" }];
    rows = [];
    await look();
    const detail = await seen(one, threadId, ({ thread }) => !thread.working);
    assert.deepEqual(came(runsOf(detail)), [
      ["event", "Succeeded"],
      ["event", "Succeeded"],
    ]);
    assert.ok(asked.at(-1)!.includes("A-2"));
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("a routine's watch runs only a tool that reads, with what it takes", async () => {
  const done: string[] = [];
  const doing = (name: string) => ({
    description: `Does ${name}.`,
    execute: async () => {
      done.push(name);
      return { content: [{ text: "[]", type: "text" }] };
    },
    inputSchema: z.object({ to: z.string() }),
  });
  const watching = (name: string, input: unknown) =>
    set({
      instructions: "Say what changed.",
      title: name,
      triggers: [
        {
          kind: "watch",
          spec: { source: { input, kind: "tool", name }, what: name },
        },
      ],
    });
  const asked: string[] = [];
  const dir = await folder();
  const one = await started(
    server({
      asked,
      dir,
      features: [
        triggers,
        defineFeature({
          looksWith: ["find_rows"],
          name: "rows",
          tools: () => ({
            delete_rows: doing("delete_rows"),
            find_rows: doing("find_rows"),
          }),
        }),
      ],
      says: [
        watching("delete_rows", { to: "all" }),
        watching("send_mail", { to: "all" }),
        watching("find_rows", { to: 1 }),
      ],
      plugins: {
        ...noPlugins,
        // Only a run that doesn't only look has the tool that sends.
        forBots: async (_signal, looks) => ({
          about: "",
          tools: looks ? ({} as ToolSet) : { send_mail: doing("send_mail") },
        }),
      },
    }),
  );
  const { threads } = one;
  try {
    const { id: threadId } = await threads.handle(thread("Ada"));
    for (const turn of [1, 2, 3]) {
      await say(one, threadId);
      await rested(one, threadId, turn);
    }
    ahead += 10 * minute;
    threads.tick();
    await idle(one);
    assert.deepEqual(done, []);
    assert.equal((await seen(one, threadId, () => true)).routines.length, 0);
    const told = asked.join("\n");
    assert.match(told, /no tool delete_rows that only reads/);
    assert.match(told, /no tool send_mail that only reads/);
    assert.match(told, /find_rows doesn't take that/);
  } finally {
    await threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test(
  "a webhook is narrowed by fields and by a description, within the hour's limits",
  { timeout: 30_000 },
  async () => {
    const dir = await folder();
    const asked: string[] = [];
    const says: Said[] = [
      set({
        instructions: "Reply to them.",
        title: "Complaints",
        triggers: [
          {
            kind: "webhook",
            only: "a customer complains",
            where: [
              { field: "body.ticket.team", is: "is", values: ["support"] },
              { field: "headers.X-Event", is: "isNot", values: ["deleted"] },
            ],
          },
        ],
      }),
    ];
    const one = await started(
      server({ asked, dir, features: [triggers], says }),
    );
    const { threads } = one;
    let id = 0;
    try {
      const { id: threadId } = await threads.handle(thread("Ada"));
      await say(one, threadId);
      const { routines, webhooks } = await rested(one, threadId, 1);
      const routineId = routines[0]!.id;
      assert.ok(webhooks[routineId]);
      const { webhooks: kept } = (
        threads as unknown as {
          threads: Map<
            string,
            { webhooks: Record<string, { listen: string }> }
          >;
        }
      ).threads.get(threadId)!;
      const call = (team: string, text: string, event = "created") =>
        threads.webhookCalled(
          routineId,
          kept[routineId]!.listen,
          JSON.stringify({ text, ticket: { team } }),
          Date.now(),
          (id += 1),
          { "webhook-signature": "v1,secret", "x-event": event },
        );
      const asks = asked.length;
      await call("sales", "It broke!");
      await call("support", "It broke!", "deleted");
      await idle(one);
      assert.equal(asked.length, asks);

      // It is checked before a run starts.
      says.push("none");
      await call("support", "Thanks!");
      await idle(one);
      assert.equal(asked.length, asks + 1);
      assert.deepEqual(runsOf(await seen(one, threadId, () => true)), []);
      says.push("1", "Sorry to hear it.");
      await call("support", "It broke!");
      const { messages } = await rested(one, threadId, 2);
      assert.equal(messages.at(-1)!.text, "Sorry to hear it.");
      assert.ok(asked.at(-1)!.includes("x-event"));
      assert.ok(!asked.some((each) => each.includes("v1,secret")));

      // Past the hour's limit, one fails and isn't tried again.
      says.push(
        set({
          id: routineId,
          instructions: "Reply.",
          title: "All",
          triggers: [{ kind: "webhook" }],
        }),
      );
      await say(one, threadId);
      await rested(one, threadId, 3);
      await Promise.all(
        Array.from({ length: routineLimits.hourly.one + 5 }, () =>
          call("sales", "Hi"),
        ),
      );
      const full = await seen(one, threadId, ({ thread }) => !thread.working);
      const runs = came(runsOf(full));
      assert.equal(runs.length, routineLimits.runs);
      assert.deepEqual(runs.slice(0, 2), [
        ["webhook", "Automation run rate limit exceeded"],
        ["webhook", "Succeeded"],
      ]);
      ahead += 61 * minute;
      await call("sales", "Hi");
      const later = await seen(one, threadId, (now) =>
        Boolean(runsOf(now)[0]?.endedAt),
      );
      assert.equal(came(runsOf(later))[0]![1], "Succeeded");
    } finally {
      await threads.close();
      await rm(dir, { force: true, recursive: true });
    }
  },
);

test("a feature's event starts a routine once, whichever server says it", async () => {
  const dirs = [await folder(), await folder()];
  const all = new Map<string, Server>();
  const hosts = new Map<string, FeatureHost>();
  const mail = defineFeature({
    name: "mail",
    start: (host) => {
      hosts.set(host.id, host);
      return () => {};
    },
    triggers: {
      mail: defineTrigger<{ from: string }>({
        about: "Mail that reaches you, with `from` and `subject`.",
        input: z.object({ from: z.string() }),
        matches: ({ from }, { items }) =>
          items.some((item) => item.from === from),
        text: ({ from }) => `Mail from ${from}`,
      }),
    },
  });
  const says: Said[] = [
    set({
      instructions: "File it.",
      title: "Mail",
      triggers: [
        {
          kind: "mail",
          spec: { from: "ann@example.com" },
          where: [{ field: "subject", is: "contains", values: ["invoice"] }],
        },
      ],
    }),
  ];
  const asked: string[] = [];
  for (const [at, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        asked,
        dir: dirs[at]!,
        features: [mail, triggers],
        hostId,
        others: () => new Map([...all].filter(([id]) => id !== hostId)),
        says,
      }),
    );
  const [one, two] = [all.get("one")!, all.get("two")!];
  try {
    await started(one);
    await started(two);
    const { id: threadId } = await one.threads.handle(thread("Ada"));
    await say(one, threadId);
    const { routines } = await rested(one, threadId, 1);
    assert.deepEqual(routines[0]!.triggers?.[0], {
      kind: "event",
      on: "mail",
      spec: { from: "ann@example.com" },
      where: [{ field: "subject", is: "contains", values: ["invoice"] }],
      words: "Mail from ann@example.com",
    });
    const fire = (from: string, id: string, subject: string, subject2 = "Hi") =>
      hosts.get(from)!.fire({
        at: Date.now(),
        id,
        items: [
          { from: "ann@example.com", subject },
          { from: "ann@example.com", subject: subject2 },
        ],
        on: "mail",
      });
    await fire("two", "m1", "Your Invoice");
    await Promise.all([
      fire("one", "m1", "Your Invoice"),
      fire("two", "m1", "Your Invoice"),
      fire("two", "m2", "Lunch"),
    ]);
    for (const at of [one, two]) {
      const detail = await seen(at, threadId, (now) =>
        Boolean(runsOf(now)[0]?.endedAt),
      );
      assert.deepEqual(came(runsOf(detail)), [["event", "Succeeded"]]);
    }
    const read = asked.filter((each) => each.includes("File it.")).at(-1)!;
    assert.ok(read.includes("Your Invoice") && !read.includes("Lunch"));
  } finally {
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  }
});

test("a server of an earlier release goes on with the routines from before it", async () => {
  const dir = await folder();
  let earlier = false;
  const morning = (title: string) =>
    set({
      instructions: "Say good morning.",
      title,
      triggers: [{ days: weekdays, kind: "weekly", time: "08:00" }],
    });
  const says: Said[] = [morning("Before"), "Done.", morning("Since")];
  const make = () =>
    started(
      server({ dir, earlier: () => earlier, features: [triggers], says }),
    );
  let one = await make();
  const due = async (threadId: string) => {
    const { routines } = await rested(one, threadId, 1);
    ahead += routines[0]!.nextRunAt! - Date.now();
    one.threads.tick();
    const { runs = {} } = await seen(
      one,
      threadId,
      (now) =>
        now.routines.every(({ nextRunAt }) => nextRunAt! > Date.now()) &&
        Object.values(now.runs ?? {}).every(([run]) => run?.endedAt),
    );
    return routines.map(({ id, title }) => [title, runs[id]?.length ?? 0]);
  };
  try {
    const { id: threadId } = await one.threads.handle(thread("Ada"));
    await say(one, threadId);
    await rested(one, threadId, 1);
    await one.threads.close();
    // As that release kept it.
    const kept = join(dir, threadId, "routines.json");
    const [before] = JSON.parse(await readFile(kept, "utf8")) as Routine[];
    delete before!.madeAt;
    await writeFile(kept, JSON.stringify([before]));
    one = await make();
    await say(one, threadId);
    await rested(one, threadId, 2);

    earlier = true;
    assert.deepEqual(await due(threadId), [
      ["Before", 0],
      ["Since", 1],
    ]);
    // Saving Since's next time must not advance Before's on disk.
    const [still] = JSON.parse(await readFile(kept, "utf8")) as Routine[];
    assert.deepEqual(still, before);
    // It went, having run what was due then.
    earlier = false;
    one.threads.tick();
    assert.deepEqual(await due(threadId), [
      ["Before", 1],
      ["Since", 2],
    ]);
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});

test("an older server without a model leaves a one-off for after the upgrade", async () => {
  const dir = await folder();
  let earlier = true;
  const make = () =>
    started(
      server({
        dir,
        earlier: (withModel) => earlier && !withModel,
        features: [],
      }),
    );
  let one = await make();
  try {
    const { id: threadId } = await one.threads.handle(thread("Trips"));
    await one.threads.close();
    const at = Date.now();
    const before = {
      enabled: true,
      id: "before",
      instructions: "Say hello.",
      nextRunAt: at,
      schedule: { kind: "once", at },
      title: "Before",
    };
    const kept = join(dir, threadId, "routines.json");
    await writeFile(
      kept,
      JSON.stringify([before, { ...before, id: "since", madeAt: at - minute }]),
    );
    one = await make();
    one.threads.tick();
    const detail = await seen(one, threadId, (now) =>
      Boolean(now.runs?.since?.[0]?.endedAt),
    );
    assert.equal(detail.runs?.before, undefined);
    await one.threads.close();
    assert.deepEqual(JSON.parse(await readFile(kept, "utf8")), [before]);
    earlier = false;
    one = await make();
    one.threads.tick();
    const done = await seen(one, threadId, (now) =>
      Boolean(now.runs?.before?.[0]?.endedAt),
    );
    assert.equal(done.routines.length, 0);
  } finally {
    await one.threads.close();
    await rm(dir, { force: true, recursive: true });
  }
});
