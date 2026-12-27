import { execFile, execFileSync, spawn } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { existsSync } from "node:fs";
import {
  access,
  chmod,
  mkdir,
  mkdtemp,
  open as openFile,
  readFile,
  readlink,
  rename,
  rm,
  writeFile,
} from "node:fs/promises";
import { createServer, type Server, type Socket } from "node:net";
import { homedir, hostname, tmpdir, userInfo } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import {
  protocol,
  sharedId,
  type Change,
  type Command,
  type Host,
  type Method,
  type Runtime,
  type RuntimeEvents,
  type RuntimeState,
} from "@wrkrsh/multibots-runtime";
import {
  challenge,
  dataFolder,
  lines,
  proof,
  proven,
  send,
  socketPath,
  tokenPath,
  type Hello,
} from "@wrkrsh/multibots-runtime/connect";
import { target } from "@wrkrsh/multibots-runtime/install";
import type { BoardElement, BoardFile } from "@wrkrsh/whiteboard/scene";

import {
  analyticsOn,
  capture,
  captureError,
  setAnalytics,
  setFlags,
  startAnalytics,
  tracked,
} from "./analytics";
import {
  Threads,
  mergeConversations,
  type Server as ThreadServer,
} from "./threads";
import { Browser } from "./browser";
import { Chatgpt } from "./chatgpt";
import { Grok } from "./grok";
import { inboxName, linkedName, Multiwork } from "./multiwork";
import { Computer } from "./computer";
import { localDisk } from "./disk";
import { features } from "./features/index";
import { localGrokBots } from "./grokBot";
import { Imessage } from "./imessage";
import { lockDataFolder } from "./lock";
import { logError } from "./log";
import { OwnModels } from "./ownModels";
import { boardName, defaultPort, type HostInfo } from "../shared/peer";
import { Peers } from "./peers";
import { Plugins } from "./plugins";
import { relay } from "./relay";
import { follow, moving, update, VERSION } from "./release";
import { largestFile, Replica } from "./replica";
import { answerer, moved, reads, router } from "./route";
import { appSealed } from "./seal";
import { hearsName } from "../shared/voice";
import { localShell } from "./tools";
import { serverVoice } from "./voice";
import { Webhooks } from "./webhooks";
import { localZone } from "./zone";

// The Multibot runtime: keeps and runs this computer's copies of the threads
// when it is a server, finds the user's other computers over Tailscale and
// routes commands to them, and answers the GUIs on this computer over its
// private socket (@wrkrsh/multibots-runtime). It starts at login and keeps
// running with every window closed.

const here = dirname(fileURLToPath(import.meta.url));

// The Chrome extension: beside a released runtime, or built from source
// when `again` runs the source.
const extensionFolder = (again: string[]) =>
  again.length > 1
    ? resolve(here, "../../out/extension")
    : join(dirname(process.execPath), "extension");
// The Multidesktop client through which threads use the screen, likewise;
// MULTIBOTS_MULTIDESKTOP names a build of one's own instead.
const multidesktopFolder = (again: string[]) =>
  (process.env.MULTIBOTS_MULTIDESKTOP &&
    resolve(process.env.MULTIBOTS_MULTIDESKTOP)) ||
  (again.length > 1
    ? resolve(here, "../../node_modules/.cache/multidesktop", target ?? "")
    : join(dirname(process.execPath), "multidesktop"));
// The folder with the app that reads and sends the user's texts, likewise.
const messagesFolder = (again: string[]) =>
  again.length > 1
    ? resolve(here, "../../dist-runtime/release")
    : dirname(process.execPath);

const appData = () =>
  process.platform === "darwin"
    ? join(homedir(), "Library/Application Support")
    : process.platform === "win32"
      ? process.env.APPDATA || join(homedir(), "AppData/Roaming")
      : process.env.XDG_CONFIG_HOME || join(homedir(), ".config");

// Opens a page in the browser of whoever uses this computer.
const openInBrowser = (url: string) =>
  spawn(
    process.platform === "darwin"
      ? "open"
      : process.platform === "win32"
        ? "explorer.exe"
        : "xdg-open",
    [url],
    { detached: true, stdio: "ignore" },
  )
    .on("error", () => {})
    .unref();

const computerName = () => {
  if (process.platform === "darwin")
    try {
      return execFileSync("scutil", ["--get", "ComputerName"], {
        encoding: "utf8",
      }).trim();
    } catch {
      // Falls back to the host name.
    }
  return hostname().replace(/\.local$/, "");
};

// The user's full name where the system knows it.
const userName = () => {
  if (process.platform === "darwin")
    try {
      return execFileSync("id", ["-F"], { encoding: "utf8" }).trim();
    } catch {
      // Falls back to the account name.
    }
  return userInfo().username;
};

const osName =
  { darwin: "macOS", linux: "Linux", win32: "Windows" }[
    process.platform as string
  ] ?? process.platform;

// This computer's id among the user's, kept across launches, and whether
// this launch made it: the computer's first.
const computerId = async (home: string) => {
  const file = join(home, "computer.json");
  const saved = await readFile(file, "utf8").then(
    (text) => JSON.parse(text) as { id: string },
    () => null,
  );
  if (saved) return { id: saved.id, first: false };
  const id = randomUUID();
  await writeFile(file, JSON.stringify({ id }));
  return { id, first: true };
};

// Whether this computer is one of the user's Multibot servers, which keep and
// run the threads: each is, until the user turns server mode off.
const serverFile = (home: string) => join(home, "server.json");
const readServerMode = (home: string) =>
  readFile(serverFile(home), "utf8").then(
    (text) => (JSON.parse(text) as { server: boolean }).server,
    () => true,
  );

// What a GUI asks often, which analytics leaves out: what only reads, and
// the whiteboard saving as the user draws.
const untracked = new Set<Command["type"]>([
  ...reads,
  "threads.list",
  "whiteboard.save",
]);

// What analytics calls a command a GUI asked, and null for one it leaves out:
// a feature's by its own name.
const trackedAs = (command: Command) => {
  if (command.type !== "feature")
    return untracked.has(command.type) ? null : command.type;
  const feature = features.find(({ name }) => name === command.feature);
  return !feature || feature.quiet?.includes(command.name as never)
    ? null
    : `${command.feature}.${command.name}`;
};

// A GUI connected over the socket, by the name it gave, with what it says it
// can do beyond its protocol, by name. One of a protocol this runtime doesn't
// speak may only ask it to `update`.
type Client = {
  socket: Socket;
  name: string;
  limited: boolean;
  can: Set<string>;
};

// What this runtime can do beyond its protocol, by name.
const canDo = features.map(({ name }) => name);

// Listens at the socket; null when another holds it, as a runtime of the
// data folder does on Windows, where the pipe is the lock.
const listen = (server: Server, path: string) =>
  new Promise<boolean>((done, fail) => {
    server.once("error", (error: NodeJS.ErrnoException) =>
      error.code === "EADDRINUSE" ? done(false) : fail(error),
    );
    server.listen(path, () => done(true));
  });

// Whether a Multibots app made with Electron is open on this data folder, which
// its single-instance lock in it tells: the app from before the runtime, which runs
// the bot itself, or a later one, which connects (`appConnected`). On
// Windows the app keeps the lock open, so no one else may write it; elsewhere
// the lock names the app by host and process.
const lockedByApp = async (home: string) => {
  if (process.platform === "win32")
    return openFile(join(home, "lockfile"), "r+").then(
      (lock) => lock.close().then(() => false),
      (error: NodeJS.ErrnoException) => error.code === "EBUSY",
    );
  const lock = await readlink(join(home, "SingletonLock")).catch(() => "");
  const [, host, pid] = /^(.+)-(\d+)$/.exec(lock) ?? [];
  if (!pid || host !== hostname()) return false;
  try {
    process.kill(Number(pid), 0);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EPERM") return false;
  }
  // The process is still that app, not another that took its number.
  const command = await new Promise<string>((done) =>
    execFile("ps", ["-p", pid, "-o", "comm="], (error, out) =>
      done(error ? "" : out),
    ),
  );
  return /multibots|openbots/i.test(command);
};

// Where a file only the Multibots app from before the runtime opens is kept,
// beside it.
const keptAside = async (file: string) => {
  for (let n = 1; ; n += 1) {
    const kept = `${file}.multibots-app${n > 1 ? `-${n}` : ""}`;
    if (
      !(await access(kept).then(
        () => true,
        () => false,
      ))
    )
      return kept;
  }
};

// What a GUI may ask before the runtime has started.
const early = new Set<Method>(["quit", "registerRenderer", "update"]);

// Starts the runtime for the data folder, with `again` the command that
// runs it again; null when another already runs for it. Settles once it has
// started, with how to stop it.
export const serve = async (again: string[]) => {
  const home = dataFolder();
  // Only the user reads their threads: another user of this computer could
  // otherwise read every conversation and file.
  await mkdir(home, { recursive: true });
  if (process.platform !== "win32") await chmod(home, 0o700);
  if (!lockDataFolder(home)) return null;
  const path = socketPath(home);
  // Only the user reads it, so only the user's GUIs prove they know it.
  // Written before the socket listens where the lock is a file, so a GUI
  // that connects reads this one; a GUI that reads the one before meanwhile
  // on Windows fails its proof, and tries again.
  const token = randomBytes(32).toString("hex");
  const writeToken = () => writeFile(tokenPath(home), token, { mode: 0o600 });
  if (process.platform !== "win32") {
    await rm(path, { force: true });
    await writeToken();
  }

  const clients = new Set<Client>();
  // The GUI that asked last, which opens what the runtime has opened.
  let asking: Client | null = null;
  const emit = <E extends keyof RuntimeEvents>(
    event: E,
    value: RuntimeEvents[E],
    requires?: string,
  ) => {
    for (const client of clients)
      if (!client.limited && (!requires || client.can.has(requires)))
        send(client.socket, { event, value });
  };
  const openFor = (client: Client | null) => (url: string) => {
    const full = [...clients].filter((client) => !client.limited);
    const to = client && full.includes(client) ? client : full.at(-1);
    if (to) send(to.socket, { event: "open", value: url });
    else openInBrowser(url);
  };
  const openUrl = (url: string) => openFor(asking)(url);

  // Everything else waits for the runtime to start. It starts only once the
  // Multibots app from before it is closed: until then it runs no thread and
  // writes nothing, and tells the GUIs why.
  let started = () => {};
  const ready = new Promise<void>((done) => (started = done));
  let methods: {
    [M in Method]?: (...args: never[]) => unknown;
  } = {};
  // Any later Multibot app connects as `Multibot <version>`. While an app
  // holds the data folder, it is the one from before only if no such GUI has
  // connected within `grace` of the runtime starting, or since.
  const grace = 10_000;
  const since = Date.now();
  const appConnected = () =>
    [...clients].some((client) => client.name.startsWith("Multibot "));
  let waiting = await lockedByApp(home);
  // Whether the app from before is open, rather than one that may yet turn out
  // to be a later one.
  let open = false;
  let begin = () => {};
  const begun = new Promise<void>((done) => (begin = done));
  const waitingState = (): RuntimeState => ({
    version: VERSION,
    user: userName(),
    hosts: [],
    chatgpt: { email: null, pending: null, signedIn: false },
    grok: { email: null, pending: null, signedIn: false },
    ownModels: { bots: [], images: [], videos: [], voice: [] },
    plugins: { composio: false, connecting: [] },
    pairing: { code: "", unpaired: [] },
    cloud: "off",
    tailscale: "stopped",
    multidesktop: { computers: null, signingIn: false, version: null },
    chrome: { connected: false, setUp: false },
    imessage: "none",
    multiwork: { error: null, linked: null, linking: null, unlinking: false },
    waiting: { appOpen: open },
    analytics: false,
  });
  const look = async () => {
    const was = open;
    const locked = (await lockedByApp(home)) && !appConnected();
    open = locked && Date.now() - since >= grace;
    // Stopping, as to move to a newer release, it leaves starting to the next.
    if (waiting && admitting && !locked) {
      waiting = false;
      begin();
    }
    if (waiting && open !== was) emit("state", waitingState());
  };
  // An app that is open closes of itself, or turns out to be the one from
  // before: looked for now and then.
  const looking = waiting ? setInterval(() => void look(), 2_000) : null;
  if (!waiting) begin();
  const whyWaiting = () =>
    open
      ? "Multibot hasn't started: an earlier Multibots app is open and runs your bot itself. Quit it."
      : "Multibot is starting. Try again in a moment.";
  let stopping: Promise<void> | null = null;
  // Waiting, there is only what GUIs asked to let end.
  let shutDown = async () => {
    if (!waiting) return;
    admitting = false;
    await Promise.race([Promise.allSettled(answering), delay(30_000)]);
  };
  const stop = (code: number) =>
    (stopping ??= (async () => {
      await shutDown();
      process.exit(code);
    })());

  // Asked to move to a new release at once, as by a GUI that needs it.
  let askedToMove = false;
  const earlyMethods: Pick<Runtime, "quit" | "registerRenderer" | "update"> = {
    registerRenderer: (command, supports) =>
      writeFile(
        join(home, "renderer.json"),
        JSON.stringify({ command, supports }),
      ).then(() => null) as never,
    // Installs the newest release, which the runtime moves to at once.
    update: (request) =>
      update(true, request).then((result) => {
        if (result.available) askedToMove = true;
        return result;
      }) as never,
    quit: () => {
      setTimeout(() => void stop(0), 100);
      return null;
    },
  };
  const tellChange = (change: Change) =>
    emit(
      "change",
      change,
      change.boardText === undefined ? undefined : boardName,
    );

  // Commands the runtime is answering, which it lets end before it stops.
  const answering = new Set<Promise<unknown>>();
  let admitting = true;
  const answer = async (
    client: Client,
    { id, method, args }: { id: number; method: Method; args: unknown[] },
  ) => {
    asking = client;
    try {
      if (client.limited && method !== "update")
        throw new Error(
          "This app speaks another protocol than Multibot's runtime: it may only ask it to update.",
        );
      if (!admitting) throw new Error("Multibot's runtime is stopping.");
      if (method === "windowCan") {
        client.can = new Set(Array.isArray(args[0]) ? args[0] : []);
        send(client.socket, { id, result: null });
        return;
      }
      if (!early.has(method)) {
        // Waiting to start: what it is waiting for, and nothing else.
        if (waiting && method === "state") {
          send(client.socket, { id, result: waitingState() });
          return;
        }
        if (waiting) throw new Error(whyWaiting());
        await ready;
      }
      const run = (
        early.has(method)
          ? earlyMethods[method as keyof typeof earlyMethods]
          : methods[method]
      ) as ((...args: unknown[]) => unknown) | undefined;
      if (!run) throw new Error(`The runtime has no ${method}.`);
      asking = client;
      const result = (await run(...args)) ?? null;
      send(client.socket, { id, result });
    } catch (error) {
      send(client.socket, {
        error: error instanceof Error ? error.message : String(error),
        id,
      });
    }
  };

  // A GUI proves it knows the token once this runtime has proven it does
  // (`proof`), then asks. One of a protocol this runtime doesn't speak
  // hears which it does, and may only ask it to update.
  const server = createServer((socket) => {
    socket.on("error", () => {});
    let client: Client | null = null;
    let hello: {
      challenge: string;
      ours: string;
      client: string;
      theirs: number;
    } | null = null;
    lines(socket, (message) => {
      if (client) {
        const asked = message as Parameters<typeof answer>[1];
        const done = answer(client, asked);
        answering.add(done);
        void done.finally(() => answering.delete(done));
        return;
      }
      if (!hello) {
        const said = message as {
          challenge?: unknown;
          protocol?: unknown;
          client?: unknown;
        };
        const theirs = String(said.challenge ?? "");
        if (!/^[0-9a-f]{64}$/.test(theirs)) return socket.destroy();
        const ours = challenge();
        hello = {
          challenge: theirs,
          client: String(said.client ?? "A GUI"),
          ours,
          theirs: Number(said.protocol),
        };
        send(socket, {
          hello: {
            challenge: ours,
            minimum: protocol,
            proof: proof(token, "runtime", theirs, ours),
            protocol,
            version: VERSION,
          } satisfies Hello & { challenge: string; proof: string },
        });
        return;
      }
      const given = (message as { proof?: unknown }).proof;
      if (!proven(proof(token, "gui", hello.ours, hello.challenge), given))
        return socket.destroy();
      client = {
        can: new Set(),
        limited: hello.theirs !== protocol,
        name: hello.client,
        socket,
      };
      clients.add(client);
      // A later app, which may be what holds the data folder.
      if (waiting) void look();
    });
    socket.on("close", () => {
      if (client) clients.delete(client);
    });
  });
  if (!(await listen(server, path))) return null;
  if (process.platform === "win32") await writeToken();

  // Moves to a newer release once nothing is under way, also while it waits to
  // start, but never as it starts, which may be going on with a thread's run:
  // stops, and `run`, which started this one, starts the release the command
  // leads to.
  let movable = () => waiting && (askedToMove || !answering.size);
  void follow(
    () => movable(),
    () => void stop(moving),
  );
  await begun;
  if (looking) clearInterval(looking);
  // What only the app from before the runtime opens stays beside each file.
  for (const file of await appSealed(home)) {
    await rename(join(home, file), await keptAside(join(home, file)));
    logError("seal", "A file an earlier app sealed was set aside.", { file });
  }

  const { id: hostId, first } = await computerId(home);
  await startAnalytics(home, hostId, first);
  const name = computerName();
  const user = userName();
  const threadsDir = join(home, "bots");

  const hostChanged = () => {
    void pushState();
    peers.hostChanged();
  };
  const chatgpt = new Chatgpt(join(home, "chatgpt.json"), hostChanged);
  const grok = new Grok(join(home, "grok.json"), hostChanged);
  const own = new OwnModels(join(home, "own-models.json"), hostChanged);
  // What it writes down and reads out outside voice chats.
  const voice = serverVoice(chatgpt, own);
  const plugins = new Plugins(
    join(home, "plugins.json"),
    () => void pushState(),
    openUrl,
  );
  const multiwork = new Multiwork(join(home, "multiwork.json"), {
    computerName: name,
    servers: () => peers.servers(),
    // The main thread goes to a computer that is linked.
    onChange: () => {
      hostChanged();
      threads?.serversChanged();
    },
    openUrl,
  });
  // This computer's Chrome, which its threads use when this is a server.
  const browser = new Browser(
    home,
    extensionFolder(again),
    again,
    () => void pushState(),
  );
  // A server's: its screen, the user's Messages on it, and its copies of the
  // threads, which it runs once it has caught up with the other servers and
  // serves.
  let computer: Computer | null = null;
  let imessage: Imessage | null = null;
  let threads: Threads | null = null;
  let serving = false;
  const self = (): HostInfo => {
    const linked = multiwork.state().linked;
    const chatgptIn = chatgpt.state().signedIn;
    const grokIn = grok.state().signedIn;
    const [calls] = own.voice(chatgptIn);
    const first = own
      .bots()
      .find(
        (entry) =>
          (entry !== "chatgpt" || chatgptIn) && (entry !== "grok" || grokIn),
      );
    return {
      can: [
        ...canDo,
        boardName,
        ...(voice.hears() ? [hearsName] : []),
        ...(linked ? [linkedName, inboxName(linked.userId)] : []),
      ],
      id: hostId,
      multiworkAccount: multiwork.account(),
      model:
        first === "chatgpt"
          ? "ChatGPT"
          : first === "grok"
            ? "Grok"
            : (first?.model ?? null),
      name,
      os: osName,
      protocol,
      running: threads?.running() ?? 0,
      screen: computer?.screen() ?? null,
      serves: serving,
      cloudAddress: peers.cloudAddress(),
      voice:
        calls?.kind === "own"
          ? { kind: "own", voices: calls.speech[0]!.voices }
          : (calls ?? null),
    };
  };
  // The servers online, this one first when it is one, as it tells the others
  // of itself: all pick the same one to write a thread.
  const servers = (): ThreadServer[] =>
    [...(serving && threads ? [self()] : []), ...peers.servers()].map(
      ({ can, cloud, id, model, multiworkAccount, name, running }) => ({
        can: can ?? [],
        cloud: cloud ?? false,
        id,
        multiworkAccount,
        name,
        ready: model !== null,
        running,
      }),
    );
  // The webhooks of the threads this server writes.
  const webhooks = new Webhooks({
    onRegistered: (routineId, saved) =>
      void threads?.registered(routineId, saved),
    onRequest: async (...request) => {
      if (!threads) throw new Error("Not a server.");
      await threads.webhookCalled(...request);
    },
  });
  const replica = new Replica({
    disk: localDisk,
    dir: threadsDir,
    fetch: (server, threadId, path) => peers.copy(server, threadId, path),
    hostId,
    manifest: (server) => peers.manifest(server),
    largest: (server) =>
      peers.servers().find(({ id }) => id === server)?.largest ?? largestFile,
    merge: (path, older, newer) =>
      threads
        ? threads.merge(path, older, newer)
        : path === "messages.json"
          ? mergeConversations(older, newer)
          : null,
    onApplied: async (threadId, path) => {
      await threads?.applied(threadId, path);
    },
    onBehind: (server, error) =>
      logError("replica", "Could not catch up with another server.", {
        error,
        server,
      }),
    send: (server, copy, signal) => peers.replicate(server, copy, signal),
    servers: () => peers.servers().map(({ id }) => id),
  });

  // What a window or another server asks, until the runtime stops taking
  // commands; those taken it lets end before it stops.
  const routing = new Set<Promise<unknown>>();
  const route = (command: Command, handedOn = false) => {
    if (!admitting) return Promise.reject(new Error(moved));
    const done = routeNow(command, handedOn);
    routing.add(done);
    void done.then(
      () => routing.delete(done),
      () => routing.delete(done),
    );
    return done;
  };
  const routeNow = router({
    threads: () => (serving ? threads : null),
    computer: () => computer,
    hostId,
    imessage: () => imessage,
    // Made below.
    get peers() {
      return peers;
    },
    replica,
  });

  // The servers this one has met since they came online.
  let met = new Set<string>();
  const serversChanged = async () => {
    const online = peers.servers().map(({ id }) => id);
    const fresh = online.filter((id) => !met.has(id));
    met = new Set(online);
    if (!threads) return;
    await Promise.all(fresh.map((id) => replica.meet(id)));
    threads?.serversChanged();
  };

  const peers = new Peers({
    answer: answerer({
      handle: (command, handedOn) => route(command, handedOn),
      // Only a server that serves takes copies, and says what it has: one
      // turning server mode off does neither, so another doing so at once
      // cannot hand it the threads.
      replica: {
        apply: async (copy) => {
          if (!serving) throw new Error("Not a server.");
          await replica.apply(copy);
        },
        copy: (threadId, path, largest) =>
          replica.copy(threadId, path, largest),
        manifest: () => {
          if (!serving) throw new Error("Not a server.");
          return replica.manifest();
        },
      },
    }),
    cloudFile: join(home, "cloud.json"),
    file: join(home, "pairing.json"),
    onChange: (change, from, status) => {
      if (status && change.threadId)
        threads?.hear(from, change.threadId, status);
      tellChange(change);
    },
    onHosts: () => {
      multiwork.serversChanged();
      void pushState();
      void serversChanged();
    },
    port: Number(process.env.MULTIBOTS_PORT) || defaultPort,
    self,
    statuses: () => (serving && threads ? threads.statuses() : []),
  });

  // A thread's whiteboard as the bot sees it, a PNG in base64, drawn by the GUI
  // installed last that can (`registerRenderer`), so the bot sees it with no
  // window open. With none, the bot is told why it has the board's elements
  // alone.
  const renderer = async () => {
    try {
      const saved = JSON.parse(
        await readFile(join(home, "renderer.json"), "utf8"),
      ) as {
        command: string[];
        supports?: { typst?: boolean };
      };
      if (saved.command?.[0] && existsSync(saved.command[0]))
        return { command: saved.command, typst: !!saved.supports?.typst };
    } catch {
      // No desktop app has registered a usable renderer here yet.
    }
    return null;
  };
  const render = async (
    input:
      | { elements: readonly BoardElement[]; files: readonly BoardFile[] }
      | { typst: string },
    signal?: AbortSignal,
  ) => {
    const document = "typst" in input;
    if (document && Buffer.byteLength(input.typst) > 128 * 1024)
      throw new Error("Split this into shorter Typst documents.");
    const registered = await renderer();
    if (!registered)
      throw new Error(
        document
          ? "Open the Multibot desktop app on this computer to typeset documents."
          : "There's no image of the board: no Multibot app is installed on this computer to draw it.",
      );
    if (document && !registered.typst)
      throw new Error(
        "Update and reopen Multibot on this computer to typeset documents.",
      );
    const { command } = registered;
    // In extraction mode AppImage reuses the same directory per image
    // and removes it on exit. Keep each render separate from the window.
    const folder =
      process.platform === "linux" &&
      (command.includes("--appimage-extract-and-run") ||
        (process.env.APPIMAGE_EXTRACT_AND_RUN &&
          command[0]!.endsWith(".AppImage")))
        ? await mkdtemp(join(tmpdir(), "multibot-render-"))
        : undefined;
    try {
      const output = await new Promise<string>((done, fail) => {
        const child = execFile(
          command[0]!,
          command.slice(1),
          {
            env: folder ? { ...process.env, TMPDIR: folder } : undefined,
            maxBuffer: (document ? 8 : 256) * 1024 * 1024,
            signal,
            timeout: document ? 15_000 : 60_000,
            windowsHide: true,
          },
          (error, stdout, stderr) =>
            error
              ? fail(
                  new Error(
                    document
                      ? stderr.trim().slice(0, 1024) ||
                          "The Typst document took too long or could not be rendered."
                      : `There's no image of the board: Multibot couldn't draw it (${stderr.trim() || error.message}).`,
                  ),
                )
              : done(stdout.trim()),
        );
        child.stdin?.on("error", fail).end(JSON.stringify(input));
      });
      if (!folder) return output;
      // The launcher also writes extracted paths to stdout, sometimes
      // directly after the JSON from an older renderer.
      const line = output
        .split("\n")
        .find((row) => row.startsWith(document ? "{" : "iVBOR"));
      if (!line) throw new Error("The Multibot renderer returned no image.");
      return line.split(join(folder, "appimage_extracted_"), 1)[0]!.trim();
    } finally {
      if (folder) await rm(folder, { recursive: true, force: true });
    }
  };
  const typeset = async (typst: string, signal?: AbortSignal) =>
    JSON.parse(await render({ typst }, signal)) as ReturnType<
      Runtime["typeset"]
    >;

  // Becomes a server: takes every thread the servers online have, then runs
  // what it writes. The first server makes the bot and its main thread.
  const startServer = async (resumed = false) => {
    computer = new Computer(
      home,
      multidesktopFolder(again),
      name,
      hostChanged,
      openUrl,
    );
    imessage = new Imessage(
      home,
      messagesFolder(again),
      () => void pushState(),
    );
    // Beside the rest, as macOS may take a while to answer: what asks it to
    // send a text waits for it.
    const texting = imessage.start().catch((error: unknown) =>
      logError("imessage", "The texts sent from here can't be read.", {
        error,
      }),
    );
    await replica.load();
    const made = new Threads({
      disk: localDisk,
      largest: largestFile,
      models: (threadId, signal) => {
        const chatgptIn = chatgpt.state().signedIn;
        const grokIn = grok.state().signedIn;
        const active = own
          .bots()
          .filter(
            (entry) =>
              (entry !== "chatgpt" || chatgptIn) &&
              (entry !== "grok" || grokIn),
          );
        if (!active.length)
          return [
            {
              model: () => {
                throw new Error(
                  "Sign in to ChatGPT or Grok, or add a model in Settings.",
                );
              },
              name: "Model",
            },
          ];
        return active.map((entry) =>
          entry === "chatgpt"
            ? { model: () => chatgpt.model(threadId, signal), name: "ChatGPT" }
            : entry === "grok"
              ? { model: () => grok.model(threadId, signal), name: "Grok" }
              : {
                  model: () => own.chatModel(entry, signal),
                  name: entry.model,
                },
        );
      },
      reach:
        "You may use the rest of the user's computers as the user would; ask before anything destructive or irreversible outside your folder.",
      shell: localShell((...args) => computer!.remoteShell(...args)),
      system: process.platform,
      timeZone: localZone,
      timers: true,
      asUser: (request) => peers.asUser(request),
      browser,
      chatgpt,
      computer,
      imessage,
      dir: threadsDir,
      hostId,
      hostName: name,
      onChange: (threadId, extra) => {
        tellChange({
          threadId,
          ...(extra?.boardText !== undefined && { boardText: extra.boardText }),
          ...(extra?.whiteboard && { whiteboard: true }),
          ...(extra?.feature && { feature: extra.feature }),
        });
        peers.changed(threadId, extra);
        if (extra?.boardText === undefined) multiwork.changed();
      },
      onError: (threadId, error) =>
        logError("threads", "Changing a thread failed.", { threadId, error }),
      analytics: { capture, captureError },
      onRunning: hostChanged,
      own,
      voice,
      plugins,
      relay: (path, init) => fetch(`${relay}${path}`, init),
      renderer,
      renderBoard: (elements, files, signal) =>
        render({ elements, files }, signal),
      typeset,
      replica,
      servers,
      earlier: (withModel) => peers.earlier(withModel),
      awaited: () =>
        peers.cloudState() === "offline" ? "Multibot Cloud" : null,
      webhooks,
      multiwork,
      ask: (command) => route(command),
      window: (name) => [...clients].some(({ can }) => can.has(name)),
    });
    threads = made;
    await made.load();
    met = new Set(peers.servers().map(({ id }) => id));
    // Each server online takes what this one wrote while they were apart
    // before any copy made since, as one coming online later does.
    await Promise.all([...met].map((id) => replica.meet(id)));
    await made.adopt(join(home, "webhooks.json"));
    serving = true;
    made.start();
    multiwork.serve({
      hook: (threadId) => made.hook(threadId),
      hooks: () => made.hooks(),
      roster: (account) => made.roster(account),
      wake: (threadId, wakeId, account, text) =>
        made.wakeFromMultiwork(threadId, wakeId, account, text),
    });
    hostChanged();
    await computer.start();
    await texting;
    // Not when it serves again after turning server mode off was refused.
    if (!resumed) await made.welcome();
  };

  // Files too large to go to another server, which turning server mode off
  // would lose: the user moves them out first.
  const tooLarge = (files: string[], limit = largestFile) =>
    new Error(
      `Move these files out of your threads' folders first. They're over ${limit / (1024 * 1024)} MiB, so they stay on this computer: ${files.join(", ")}`,
    );

  // Stops being a server: its runs end first, what they were reading saved for
  // the next server, then another that still serves takes every thread, and
  // only then are its copies let go. With none to take them, or with files only
  // it has, it serves again.
  const stopServer = async () => {
    const large = await replica.large();
    if (large.length) throw tooLarge(large);
    // Takes no more commands, then lets those taken, and the runs, end, with
    // what they write here: their copies go with the threads below, rather than
    // keep the servers sending here what it no longer takes.
    const stopping = threads;
    threads = null;
    multiwork.serve(null);
    replica.holdCopies();
    try {
      await stopping?.close();
    } finally {
      replica.sendCopies();
    }
    serving = false;
    computer?.close();
    computer = null;
    imessage?.close();
    imessage = null;
    hostChanged();
    // What the threads' shells left running wrote since the last scan goes too:
    // handed, then looked for again, until a look finds nothing new, a few
    // times at most. A thread whose files can't be read keeps them here.
    let unread: unknown = null;
    const scanAll = async () => {
      let changed = 0;
      for (const threadId of [...replica.ids(), sharedId])
        changed += await replica.scan(threadId).catch((error: unknown) => {
          unread ??= error;
          return 0;
        });
      return changed;
    };
    await scanAll();
    // With no threads, and nothing in the folder they share, only what marks
    // threads deleted is left, handed like them to a server online when there
    // is one, which hands it on to the rest as they meet, so none brings a
    // thread back.
    const empty = !replica.folders().length;
    let kept = empty;
    let settled = empty && !peers.servers().length;
    // Threads go to a server online that takes them all, with every file.
    let over: Error | null = null;
    for (let pass = 0; pass < 3 && unread === null && !settled; pass += 1) {
      let handed = false;
      for (const { id, largest } of peers.servers()) {
        if ((await replica.hand(id).catch(() => null))?.size !== 0) continue;
        const stay = await replica.large(id).catch(() => []);
        if (stay.length) over = tooLarge(stay, largest);
        else handed = true;
      }
      if (!handed) break;
      kept = true;
      settled = (await scanAll()) === 0;
    }
    const left =
      settled && unread === null
        ? await replica.large().catch((error: unknown) => {
            unread = error;
            return [];
          })
        : [];
    if (unread !== null || !settled || left.length) {
      await startServer(true);
      throw unread !== null
        ? new Error(
            `Your threads' files couldn't all be read, so this computer keeps them: ${unread instanceof Error ? unread.message : String(unread)}`,
          )
        : !kept
          ? (over ??
            new Error(
              "Turn on server mode on another of your computers first, so it keeps your threads.",
            ))
          : !settled
            ? new Error(
                empty
                  ? "None of your other computers took which threads you deleted. Try again once one can be reached."
                  : "Your threads' files kept changing as they were handed over. Try again once what their shells started has stopped.",
              )
            : tooLarge(left);
    }
    await replica.clear();
  };

  const setServer = async (on: boolean) => {
    if (on === serving) return;
    if (on) await startServer();
    else await stopServer();
    await writeFile(serverFile(home), JSON.stringify({ server: on }));
    hostChanged();
    emit("change", { threadId: null } satisfies Change);
  };

  const state = (): RuntimeState => ({
    version: VERSION,
    chatgpt: chatgpt.state(),
    grok: grok.state(),
    ownModels: own.state(),
    plugins: plugins.state(),
    hosts: [
      { ...self(), online: true, self: true } satisfies Host,
      ...peers.hosts(),
    ],
    multidesktop: computer?.multidesktop() ?? {
      computers: null,
      signingIn: false,
      version: null,
    },
    chrome: browser.state(),
    imessage: imessage?.state() ?? "none",
    multiwork: multiwork.state(),
    waiting: null,
    pairing: peers.pairing(),
    cloud: peers.cloudState(),
    tailscale: peers.tailscale,
    analytics: analyticsOn(),
    user,
  });
  const pushState = async () => emit("state", state());

  await chatgpt.load();
  await grok.load();
  await own.load();
  await plugins.load();
  await multiwork.load();
  await peers.load();
  await peers.start();
  await browser
    .start()
    .catch((error: unknown) =>
      logError("browser", "Chrome's connection failed to start.", { error }),
    );
  if (await readServerMode(home)) await startServer();
  multiwork.start();

  // Where a thread's folder, or a file in it, is on this computer: the folder
  // always, made when missing, and a file only on a server, which has it, of a
  // thread that isn't a feature's own.
  const localPath = async (threadId: string, file: string | null) => {
    const folder = resolve(threadsDir, threadId, "files");
    if (dirname(dirname(folder)) !== resolve(threadsDir))
      throw new Error("That isn't one of your threads.");
    if (file === null) {
      await mkdir(folder, { recursive: true });
      return folder;
    }
    if (!threads || threads.elsewhere(threadId)) return null;
    const found = resolve(folder, file);
    if (!found.startsWith(folder + sep))
      throw new Error("That file is outside the thread's folder.");
    return found;
  };

  // What a GUI asks, the user's actions recorded by name and outcome.
  // The wire describes resolved values. A handler can also return a promise.
  const all: {
    [M in Exclude<Method, keyof typeof earlyMethods | "windowCan">]: (
      ...args: Parameters<Runtime[M]>
    ) => ReturnType<Runtime[M]> | Promise<ReturnType<Runtime[M]>>;
  } = {
    typeset: (source) => typeset(source),
    state: () => state(),
    call: ((command: Command) => {
      const action = trackedAs(command);
      return action ? tracked(action, () => route(command)) : route(command);
    }) as never,
    setServer: (on) => tracked("server", () => setServer(on)) as never,
    signIn: () => tracked("sign-in", () => chatgpt.signIn()) as never,
    signOut: () => tracked("sign-out", () => chatgpt.signOut()) as never,
    signInGrok: () => tracked("sign-in-grok", () => grok.signIn()) as never,
    signOutGrok: () => tracked("sign-out-grok", () => grok.signOut()) as never,
    pair: (code) => tracked("pair", () => peers.pair(code)) as never,
    turnOnCloud: (invite, key) =>
      tracked("turn-on-cloud", () =>
        peers.turnOnCloud(invite, key, localZone()),
      ) as never,
    changeCloudKey: (key) =>
      tracked("change-cloud-key", () => peers.changeCloudKey(key)) as never,
    turnOffCloud: () =>
      tracked("turn-off-cloud", () => peers.turnOffCloud()) as never,
    servedModels: (address, key) => own.served(address, key) as never,
    connectModel: (kind, input, attempt) =>
      tracked("connect-model", () =>
        own.connect(kind, input, attempt),
      ) as never,
    cancelConnectModel: (attempt) => own.cancelConnect(attempt) as never,
    disconnectModel: (id) =>
      tracked("disconnect-model", () => own.disconnect(id)) as never,
    orderModels: (list, order) =>
      tracked("order-models", () => own.order(list, order)) as never,
    setComposioKey: (key) =>
      tracked("composio-key", () => plugins.setKey(key)) as never,
    plugins: (query) => plugins.plugins(query) as never,
    connectPlugin: (slug) =>
      tracked("connect-plugin", () => plugins.connect(slug)) as never,
    disconnectPlugin: (slug) =>
      tracked("disconnect-plugin", () => plugins.disconnect(slug)) as never,
    allowScreen: () =>
      tracked("allow-screen", () => computer?.allow()) as never,
    allowImessage: () =>
      tracked("allow-imessage", () => imessage?.allow()) as never,
    setUpChrome: () => tracked("set-up-chrome", () => browser.setUp()) as never,
    signInMultidesktop: () => {
      // The link comes later, when another may have asked since.
      const open = openFor(asking);
      return tracked("sign-in-multidesktop", () =>
        computer?.signIn(open),
      ) as never;
    },
    linkMultiwork: (to) =>
      tracked("link-multiwork", () => multiwork.link(to)) as never,
    unlinkMultiwork: () =>
      tracked("unlink-multiwork", () => multiwork.unlink()) as never,
    grokBots: () => localGrokBots(appData()) as never,
    setAnalytics: (on) =>
      setAnalytics(on).then(() => void pushState()) as never,
    setFlags: (flags) => {
      setFlags(flags);
    },
    track: (action, succeeded) => {
      capture("action completed", { action, succeeded });
    },
    reportError: (scope, msg, error) => {
      captureError(scope, msg, error);
    },
    localPath: (threadId, file) => localPath(threadId, file) as never,
  };
  methods = all;

  // Takes no more commands, lets those taken end with their writes, then stops
  // every thread's run, with what its shell started, the webhooks, the desktop
  // and then the peers: peering stays open until the runs have saved, and sent
  // on, their steps, for up to ten seconds; then what still waits on another
  // server stops, so what is queued behind it is written here, for up to ten
  // seconds more.
  const drained = async () => {
    while (answering.size || routing.size)
      await Promise.allSettled([...answering, ...routing]);
  };
  shutDown = async () => {
    admitting = false;
    chatgpt.cancel();
    grok.cancel();
    server.close();
    await Promise.race([drained(), delay(30_000)]);
    for (const client of clients) client.socket.destroy();
    multiwork.close();
    const settled = threads?.close();
    computer?.close();
    imessage?.close();
    void browser.close();
    await Promise.race([settled, delay(10_000)]);
    replica.holdCopies();
    await Promise.race([settled, delay(10_000)]);
    peers.close();
  };
  process.on("SIGTERM", () => void stop(0));
  process.on("SIGINT", () => void stop(0));
  movable = () =>
    askedToMove ||
    (admitting &&
      !answering.size &&
      !routing.size &&
      (threads?.idle() ?? true));
  started();
  // GUIs told it was waiting learn it has started.
  void pushState();
  return { stop };
};
