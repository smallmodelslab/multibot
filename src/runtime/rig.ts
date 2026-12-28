import { MockLanguageModelV4 } from "ai/test";
import { mkdtemp, readFile, rename, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type {
  Command,
  FeatureCommands,
  ThreadDetail,
} from "@wrkrsh/multibots-runtime";
import { boardGridName, boardName, type HostInfo } from "../shared/peer";
import { Threads } from "./threads";
import { localDisk } from "./disk";
import type { Feature } from "./features";
import { features as everyFeature } from "./features/index";
import { draftRouting } from "./multiwork";
import type { OwnModel } from "./ownModels";
import { largestFile, Replica } from "./replica";
import { router } from "./route";
import { liveText, streamed } from "./streamed";
import type { Shell } from "./tools";
import type { ServerVoice } from "./voice";

// Servers for tests and measurements (README, "Adding a feature"): the
// runtime's own threads and copies in folders of their own, but for the model,
// which says what it is told to, and the keychain, which seals nothing here.
// Nothing of the user's is read: no Messages, screen, Chrome or tailnet.

const usage = {
  inputTokens: {
    cacheRead: undefined,
    cacheWrite: undefined,
    noCache: 1,
    total: 1,
  },
  outputTokens: { reasoning: undefined, text: 1, total: 1 },
};

// What the model is asked, each time, and what it answers: the next of `says`,
// words, a tool's call or several at once, as they are or as a function has
// them, which hears the run being stopped, then "Done."; or, for threads that
// run at once, what `says` makes of what it is asked.
type Call = { tool: string; input: unknown };
type Answer = string | Call | Call[];
export type Said = Answer | ((signal: AbortSignal) => Promise<Answer>);
export type Says = Said[] | ((asked: string) => Said | Promise<Said>);
const stubModel = (says: Says, asked: string[]) => () => {
  const generate = async (
    options: Parameters<MockLanguageModelV4["doGenerate"]>[0],
  ) => {
    const ask = JSON.stringify([options.prompt, options.tools]);
    asked.push(ask);
    const said = Array.isArray(says)
      ? (says.shift() ?? "Done.")
      : await says(ask);
    const next =
      typeof said === "function" ? await said(options.abortSignal!) : said;
    return typeof next === "string"
      ? {
          content: [{ text: next, type: "text" as const }],
          finishReason: { raw: undefined, unified: "stop" as const },
          usage,
          warnings: [],
        }
      : {
          content: [next].flat().map(({ input, tool }) => ({
            input: JSON.stringify(input),
            toolCallId: crypto.randomUUID(),
            toolName: tool,
            type: "tool-call" as const,
          })),
          finishReason: { raw: undefined, unified: "tool-calls" as const },
          usage,
          warnings: [],
        };
  };
  const model: MockLanguageModelV4 = new MockLanguageModelV4({
    doGenerate: (options) =>
      liveText.getStore()
        ? streamed(
            "Stub",
            (abortSignal) => model.doStream({ ...options, abortSignal }),
            options.abortSignal,
          )
        : generate(options),
    doStream: async (options) => {
      const answer = await generate(options);
      return {
        stream: new ReadableStream({
          start(controller) {
            controller.enqueue({ type: "stream-start", warnings: [] });
            for (const part of answer.content) {
              if (part.type === "text") {
                controller.enqueue({ type: "text-start", id: "out" });
                for (const delta of [
                  part.text.slice(0, 5),
                  part.text.slice(5),
                ]) {
                  if (delta)
                    controller.enqueue({
                      type: "text-delta",
                      id: "out",
                      delta,
                    });
                }
                controller.enqueue({ type: "text-end", id: "out" });
              } else controller.enqueue(part);
            }
            controller.enqueue({
              type: "finish",
              finishReason: answer.finishReason,
              usage,
            });
            controller.close();
          },
        }),
      };
    },
  });
  return {
    about: "a stub",
    contextWindow: 200_000,
    model,
    providerOptions: {},
    tools: {},
  };
};

const disk = {
  ...localDisk,
  readSealed: async <T>(path: string) =>
    JSON.parse((await readFile(path)).toString()) as T,
  unseal: async <T>(saved: Buffer) => JSON.parse(saved.toString()) as T,
  // Like seal.ts, let a concurrent reader see either complete version.
  writeSealed: async (path: string, value: unknown) => {
    const pending = `${path}.${crypto.randomUUID()}.tmp`;
    await writeFile(pending, JSON.stringify(value));
    await rename(pending, path);
  },
};

const no = (what: string) => () => Promise.reject(new Error(what));

// No app connected, for a test to add to.
export const noPlugins: ConstructorParameters<typeof Threads>[0]["plugins"] = {
  apps: async () => null,
  forBots: async () => ({ about: "", tools: {} }),
  ready: () => false,
  run: no("no plugins"),
  upload: no("no plugins"),
};

export type Server = {
  threads: Threads;
  replica: Replica;
  ready: () => boolean;
  // What it told windows changed, in order, and who hears each as it does.
  changes: unknown[];
  heard: Set<() => void>;
  // Asks it as a window there or another server does.
  ask: (command: Command, handedOn?: boolean) => Promise<unknown>;
  can: string[];
};

// A server in a folder of its own, with the features given, or every one:
// its model says `says` in turn, what it is asked each time added to `asked`,
// its copies go to the `others` it reaches now, by id, which answer what it
// asks of them, and it hears and speaks with `voice`, if given one, its voice
// chats on `own`. Its shell and its plugins are what a test gives.
export const server = ({
  asked = [],
  browser = {
    send: no("no Chrome"),
    state: () => ({ connected: false, setUp: false }),
  },
  computer = {},
  dir,
  earlier = () => false,
  features,
  hostId = "one",
  imessage = {},
  makers = {},
  multiwork = {},
  onError = (_threadId, error) => {
    throw error;
  },
  others = () => new Map(),
  own = { voice: () => [] },
  plugins = noPlugins,
  ready = () => true,
  renderBoard,
  typeset,
  relay = no("no relay"),
  says = [],
  shell = no("no shell"),
  voice,
}: {
  dir: string;
  // What it has of a computer, when a test is about it.
  browser?: ConstructorParameters<typeof Threads>[0]["browser"];
  computer?: Partial<ConstructorParameters<typeof Threads>[0]["computer"]>;
  // Whether a server of an earlier release is online.
  earlier?: (withModel?: boolean) => boolean;
  features?: Feature[];
  hostId?: string;
  imessage?: Partial<ConstructorParameters<typeof Threads>[0]["imessage"]>;
  onError?: ConstructorParameters<typeof Threads>[0]["onError"];
  says?: Says;
  asked?: string[];
  // The models it makes images and videos with: none, unless given.
  makers?: Partial<Record<"images" | "videos", OwnModel[]>>;
  // What it has of Multiwork, when a test is about it.
  multiwork?: Partial<ConstructorParameters<typeof Threads>[0]["multiwork"]>;
  others?: () => Map<string, Server>;
  own?: Pick<ConstructorParameters<typeof Threads>[0]["own"], "voice">;
  voice?: ServerVoice;
  plugins?: typeof noPlugins;
  ready?: () => boolean;
  renderBoard?: ConstructorParameters<typeof Threads>[0]["renderBoard"];
  typeset?: ConstructorParameters<typeof Threads>[0]["typeset"];
  shell?: Shell["run"];
  relay?: (path: string, init?: RequestInit) => Promise<Response>;
}): Server => {
  const can = [
    ...(features ?? everyFeature).map(({ name }) => name),
    boardName,
    boardGridName,
    draftRouting,
  ];
  const changes: unknown[] = [];
  const heard = new Set<() => void>();
  const replica: Replica = new Replica({
    dir,
    disk,
    fetch: (from, threadId, path) =>
      others().get(from)!.replica.copy(threadId, path),
    hostId,
    largest: () => largestFile,
    manifest: async (of) => others().get(of)!.replica.manifest(),
    merge: (path, older, newer) => threads.merge(path, older, newer),
    onApplied: (threadId, path) => threads.applied(threadId, path),
    onBehind: () => {},
    send: async (to, copy) => {
      await others().get(to)!.replica.apply(copy);
    },
    servers: () => [...others().keys()],
  });
  const threads: Threads = new Threads({
    analytics: { capture: () => {}, captureError: () => {} },
    ask: (command) => ask(command),
    awaited: () => null,
    browser,
    chatgpt: {
      request: no("no ChatGPT"),
      state: () => ({ email: null, pending: null, signedIn: false }),
      voiceCall: no("no voice"),
    },
    computer: {
      others: () => [],
      target: (name) => name,
      reads: () => false,
      repls: () => {
        throw new Error("no screen");
      },
      screen: () => null,
      take: () => {
        throw new Error("no screen");
      },
      turn: () => {
        throw new Error("no screen");
      },
      ...computer,
    },
    dir,
    disk,
    earlier,
    features,
    hostId,
    hostName: hostId,
    imessage: {
      conversations: no("no Messages"),
      reads: () => false,
      recipient: no("no Messages"),
      state: () => "none",
      texts: no("no Messages"),
      ...imessage,
    },
    largest: largestFile,
    models: () =>
      ready() ? [{ model: stubModel(says, asked), name: "Stub" }] : [],
    multiwork: {
      answer: no("no Multiwork"),
      answers: () => false,
      forBot: async () => ({ about: "", tools: {} }),
      showDrafts: no("no Multiwork"),
      ...multiwork,
    },
    onChange: (threadId, extra) => {
      changes.push({ threadId, ...extra });
      for (const each of [...heard]) each();
    },
    onError,
    onRunning: () => {},
    own: { makers: (of) => makers[of] ?? [], ...own },
    plugins,
    reach: "",
    relay,
    renderBoard,
    typeset,
    replica,
    servers: () =>
      [
        { can, id: hostId, ready: ready() },
        ...[...others()].map(([id, other]) => ({
          can: other.can,
          id,
          ready: other.ready(),
        })),
      ].map((each) => ({
        ...each,
        cloud: false,
        name: each.id,
        running: 0,
      })),
    shell: { name: "sh", run: shell },
    system: "test",
    timeZone: () => "UTC",
    timers: false,
    voice,
    asUser: () => null,
    webhooks: {
      delete: () => {},
      listen: () => {},
    },
  });
  const ask = router({
    threads: () => threads,
    computer: () => null,
    hostId,
    imessage: () => null,
    peers: {
      call: (id, command) => others().get(id)!.ask(command),
      handOn: (id, command) => others().get(id)!.ask(command, true),
      servers: () =>
        [...others()].map(([id, other]) => ({
          can: other.can,
          id,
          name: id,
          serves: true,
        })) as HostInfo[],
    },
    replica,
  });
  return { ask, threads, can, changes, heard, replica, ready };
};

export const started = async (made: Server) => {
  await made.replica.load();
  await made.threads.load();
  made.threads.start();
  return made;
};

type ServerOptions = Omit<
  Parameters<typeof server>[0],
  "dir" | "hostId" | "others"
>;

// Two servers whose link a test can take down and bring back.
export const pair = async (
  options: (id: string, index: number) => ServerOptions = () => ({}),
) => {
  const dirs = [await folder(), await folder()];
  const link = { on: true };
  const all = new Map<string, Server>();
  for (const [index, hostId] of ["one", "two"].entries())
    all.set(
      hostId,
      server({
        ...options(hostId, index),
        dir: dirs[index]!,
        hostId,
        others: () =>
          new Map(link.on ? [...all].filter(([id]) => id !== hostId) : []),
      }),
    );
  const one = all.get("one")!;
  const two = all.get("two")!;
  const close = async () => {
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { force: true, recursive: true });
  };
  try {
    await started(one);
    await started(two);
    return { all, close, dirs, link, one, two };
  } catch (error) {
    await close();
    throw error;
  }
};

export const askFeature =
  <C extends FeatureCommands>(feature: string) =>
  ({ threads }: Server, threadId?: string) =>
  <K extends keyof C & string>(name: K, input: C[K]["input"]) =>
    threads.handle({
      feature,
      input,
      name,
      threadId,
      type: "feature",
    }) as Promise<C[K]["result"]>;

export const until = async (
  what: () => Promise<boolean> | boolean,
  timeout = 2000,
) => {
  for (const end = Date.now() + timeout; !(await what());) {
    if (Date.now() > end) return false;
    await new Promise((wait) => setTimeout(wait, 5));
  }
  return true;
};

// Wakes the bot in a thread with what isn't the user's word.
export const wake = (at: Server, threadId: string, text: string) => {
  type Inside = {
    threads: Map<string, object>;
    wake: (threadId: string, thread: object, text: string) => Promise<unknown>;
  };
  const inside = at.threads as unknown as Inside;
  return inside.wake(threadId, inside.threads.get(threadId)!, text);
};

// A thread's conversation once it rests with `replies` of its own.
export const rested = (
  at: Server,
  threadId: string,
  replies: number,
  within = 5000,
) =>
  new Promise<ThreadDetail>((done, fail) => {
    const never = setTimeout(() => {
      at.heard.delete(look);
      fail(new Error("The bot never rested."));
    }, within);
    const look = async () => {
      const detail = await at.threads.handle({ threadId, type: "thread.get" });
      const said = detail?.messages.filter(({ role }) => role === "bot");
      if (!detail || detail.thread.working || said!.length < replies) return;
      clearTimeout(never);
      at.heard.delete(look);
      done(detail);
    };
    at.heard.add(look);
    void look();
  });

// Once a server does nothing more: no run, no look at what is due.
export const idle = async ({ threads }: Server) => {
  const { runs } = threads as unknown as { runs: Set<Promise<unknown>> };
  while (runs.size) await Promise.allSettled(runs);
};

export const folder = () => mkdtemp(join(tmpdir(), "multibots-features-"));
export const thread = (title: string) =>
  ({ title, type: "thread.create" }) as const;
