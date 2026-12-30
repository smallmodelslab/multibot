import { fetch as streamingFetch } from "expo/fetch";
import { File, Paths } from "expo-file-system";
import { useEffect, useSyncExternalStore } from "react";
import { AppState } from "react-native";

import {
  ask,
  askAt,
  cloudId,
  codeLength,
  defaultPort,
  formatCode,
  normalizeCode,
  readEvents,
  Unpaired,
  type HostInfo,
} from "../../src/shared/peer";
import { thinking } from "../../src/shared/attention";
import { icons, type IconName } from "../../src/shared/icons";
import type { Team } from "../../src/shared/features/team";
import {
  createStore,
  featureAsk,
  featureKey,
  keyParts,
  threadKey,
  threadsKey,
  whiteboardKey,
} from "../../src/shared/store";
import {
  protocol,
  type Bot,
  type Command,
  type CommandName,
  type Commands,
  type Host,
  type ResultOf,
  type Thread,
  type ThreadDetail,
} from "@wrkrsh/multibots-runtime";

// The user's computers running Multibot, reached over their tailnet as they
// reach each other: the phone is one of the user's devices there, and holds
// the pairing code they share, so their computers answer it. It asks the
// servers among them about the bot's threads, keeps none of its own, and
// listens for none.

export const messageOf = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

const readJson = <T>(file: File, fallback: T): T => {
  try {
    return file.exists ? (JSON.parse(file.textSync()) ?? fallback) : fallback;
  } catch {
    return fallback;
  }
};

// The addresses of the computers the user added, and of those found
// through them.
const saved = new File(Paths.document, "computers.json");
let addresses = readJson<string[]>(saved, []);
const remember = (address: string) => {
  if (addresses.includes(address)) return;
  addresses = [...addresses, address];
  void saved.write(JSON.stringify(addresses));
};

// The pairing code the phone signs its requests with.
const pairingFile = new File(Paths.document, "pairing.json");
let { code } = readJson(pairingFile, { code: "" });

type Connection = { address: string; info: HostInfo; stop: AbortController };
const connections = new Map<string, Connection>();
const connecting = new Set<string>();
// The addresses whose Multibot holds another code.
const unpaired = new Set<string>();

// What the screens show of the computers: those it reaches, the addresses
// of those it cannot, the user's Multibot Cloud, which only their computers
// reach, and the phone's pairing code.
type Computers = {
  cloud: Pick<Host, "id" | "name" | "online" | "protocol" | "serves"> | null;
  code: string;
  hosts: Host[];
  offline: { address: string; unpaired: boolean }[];
};
let computers: Computers = { cloud: null, code: "", hosts: [], offline: [] };
const listeners = new Set<() => void>();
// A preview is only valid for the pairing that supplied the file.
export let pairing = { previews: new Map<string, string>() };

// Why the phone can't use a computer's Multibot, whose release says things
// another way; null when it can.
export const outdated = ({
  name,
  protocol: spoken,
}: Pick<Host, "name" | "protocol">) =>
  spoken === protocol
    ? null
    : spoken > protocol
      ? `Update this app to use Multibot on ${name}.`
      : `Update Multibot on ${name} to use it from this phone.`;

// Whether a computer is a server, which one to be updated says its own way.
const isServer = ({ server, serves }: HostInfo) => serves || Boolean(server);

// The servers it can ask, by id: the threads are read anew whenever they
// change, such as when the first comes.
const serversOf = (hosts: HostInfo[]) =>
  hosts
    .filter((host) => host.serves && !outdated(host))
    .map((host) => host.id)
    .sort()
    .join(" ");
const publish = () => {
  const reached = [...connections.values()];
  const before = serversOf(computers.hosts);
  const cloudAddress = reached.find(({ info }) => info.cloudAddress)?.info
    .cloudAddress;
  computers = {
    cloud: cloudAddress
      ? {
          id: cloudId(cloudAddress),
          name: "Multibot Cloud",
          online: true,
          protocol,
          serves: true,
        }
      : null,
    code: formatCode(code) ?? "",
    hosts: reached.map(({ info }) => ({
      ...info,
      online: true,
      self: false,
      serves: isServer(info),
    })),
    offline: addresses
      .filter((address) => !reached.some((each) => each.address === address))
      .map((address) => ({ address, unpaired: unpaired.has(address) })),
  };
  if (serversOf(computers.hosts) !== before) store.changed({ threadId: null });
  for (const listener of listeners) listener();
};

export const useComputers = () =>
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => computers,
  );

// What the computer at `address` answers, or null when it doesn't; it
// throws `Unpaired` when it holds another code.
const get = async (address: string, path: string, withCode = code) => {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 3000);
  try {
    const response = await ask(address, withCode, path, {
      signal: stop.signal,
    });
    return response.ok ? ((await response.json()) as unknown) : null;
  } catch (error) {
    if (error instanceof Unpaired) throw error;
    return null;
  } finally {
    clearTimeout(timer);
  }
};

// A stream that says nothing, not even its heartbeat, for this long went
// away without closing, as when the phone changed networks.
const silentMs = 60_000;

// `withCode` is the code the connection began with: a stream that answers
// after the code changed is let go.
const follow = async (
  hostId: string,
  connection: Connection,
  withCode: string,
) => {
  const events = await ask(connection.address, withCode, "/events", {
    fetch: streamingFetch,
    signal: connection.stop.signal,
  });
  if (!events.ok || !events.body || withCode !== code) {
    connection.stop.abort();
    throw new Error("No events.");
  }
  connections.set(hostId, connection);
  publish();
  // What changed while it was away is read anew.
  store.changed({ threadId: null });
  let timer = setTimeout(() => connection.stop.abort(), silentMs);
  void readEvents(
    events.body,
    (event) => {
      if (connections.get(hostId) !== connection) return;
      if ("host" in event) {
        connection.info = event.host;
        publish();
      } else if (!outdated(connection.info)) store.changed(event);
    },
    () => {
      clearTimeout(timer);
      timer = setTimeout(() => connection.stop.abort(), silentMs);
    },
  )
    .catch(() => {
      // Gone: it closed, slept or left the tailnet.
    })
    .finally(() => {
      clearTimeout(timer);
      connection.stop.abort();
      const gone = connections.get(hostId) === connection;
      if (gone) connections.delete(hostId);
      publish();
      // What it no longer answered is asked of another.
      const left = [...connections.values()];
      if (gone && left.some(({ info }) => isServer(info) && !outdated(info)))
        store.changed({ threadId: null });
    });
};

const connect = async (address: string) => {
  if (
    connecting.has(address) ||
    [...connections.values()].some((each) => each.address === address)
  )
    return;
  connecting.add(address);
  const withCode = code;
  try {
    const info = (await get(address, "", withCode)) as HostInfo | null;
    if (withCode !== code) return;
    if (unpaired.delete(address)) publish();
    if (!info || connections.has(info.id)) return;
    await follow(
      info.id,
      { address, info, stop: new AbortController() },
      withCode,
    );
    await discover(address);
  } catch (error) {
    if (
      error instanceof Unpaired &&
      withCode === code &&
      !unpaired.has(address)
    ) {
      unpaired.add(address);
      publish();
    }
    // Otherwise out of reach for now.
  } finally {
    connecting.delete(address);
  }
};

// The user's other computers, as the one at `address` reaches them.
const discover = async (address: string) => {
  const found = await askAt<string[]>(address, code, "/peers").catch(
    () => null,
  );
  for (const each of found ?? []) {
    remember(each);
    void connect(each);
  }
};

// Every computer it knows, again, while the app is open.
const reach = () => {
  for (const address of addresses) void connect(address);
  for (const { address } of connections.values()) void discover(address);
  publish();
};
setInterval(() => {
  if (AppState.currentState === "active") reach();
}, 15_000);
AppState.addEventListener("change", (state) => {
  if (state === "active") reach();
});
reach();

// The computer at the address the user typed, which must answer to the code
// they typed before either is kept; or only a new code, for the computers it
// knows.
export const addComputer = async (typedAddress: string, typedCode: string) => {
  const next = normalizeCode(typedCode);
  if (next.length !== codeLength)
    throw new Error(
      "A pairing code has 20 letters and digits. Find it in Settings on your computer.",
    );
  const typed = typedAddress.trim();
  const address = !typed
    ? null
    : /:\d+$/.test(typed)
      ? typed
      : `${typed}:${defaultPort}`;
  if (address && !(await get(address, "", next)))
    throw new Error(
      "No Multibot answered there. Check the address, and that this phone is on the same Tailscale account.",
    );
  if (next !== code) {
    code = next;
    void pairingFile.write(JSON.stringify({ code }));
    for (const connection of connections.values()) connection.stop.abort();
    connections.clear();
    unpaired.clear();
    pairing = { previews: new Map() };
    store.reset();
    seen = {};
    void seenFile.write("{}");
    for (const listener of seenListeners) listener();
  }
  if (address) remember(address);
  reach();
};

// Asks a server, which hands a thread's command to the one writing the thread;
// a screen is its computer's own.
export const call = async <K extends CommandName>(
  command: { type: K } & Commands[K]["args"],
) => {
  // A feature's command may name a computer, or leave it to any server.
  const hostId = "hostId" in command ? command.hostId : undefined;
  // One that knows of icons first, as an older one leaves them out.
  const knows = ({ info }: Connection) => (info.can?.includes("icons") ? 1 : 0);
  const servers = [...connections.values()]
    .filter(({ info }) => isServer(info))
    .sort((a, b) => knows(b) - knows(a));
  const connection = hostId
    ? connections.get(hostId)
    : (servers.find(({ info }) => !outdated(info)) ?? servers[0]);
  if (!connection)
    throw new Error(
      hostId
        ? "That computer is offline."
        : "None of your Multibot servers is online.",
    );
  const why = outdated(connection.info);
  if (why) throw new Error(why);
  const before = pairing;
  const reply = await askAt<ResultOf<K>>(
    connection.address,
    code,
    "/call",
    command as Command,
  );
  if (before !== pairing)
    throw new Error("This phone has a different pairing code now.");
  return reply;
};

// What every screen reads, loaded from the servers. The whiteboard is an
// image a server draws.
export const store = createStore((key) => {
  const [kind, threadId] = keyParts(key);
  return kind === "threads"
    ? call({ type: "threads.list" })
    : kind === "whiteboard"
      ? call({ threadId, type: "whiteboard.image" })
      : kind === "feature"
        ? call({ ...featureAsk(key), type: "feature" })
        : call({ threadId, type: "thread.get" });
});
export const teamsKey = featureKey("team", "list", null, null);
export { threadKey, threadsKey, whiteboardKey };

const useEntry = <T>(key: string) => {
  return useSyncExternalStore(
    (listener) => store.watch(key, listener),
    () => store.get(key) as T | undefined,
  );
};

// Why an entry could not be read the last time, as the threads or a
// whiteboard.
export const useFailure = (key: string) => {
  return useSyncExternalStore(
    (listener) => store.watch(key, listener),
    () => {
      const failure = store.failure(key);
      return failure ? messageOf(failure.error) : null;
    },
  );
};

export type ThreadList = ResultOf<"threads.list">;

// A conversation as the screens show it: one of the bot's threads, of which
// the main one goes by the bot's own name; or the user's own chat with a team
// bot.
export type Chat = {
  bot: Pick<Bot, "accessories" | "hue" | "name">;
  kind: "main" | "team" | "thread";
  thread: Thread;
  title: string;
  // Why nothing can be said in it now, as with a team bot that is away; null
  // when it can.
  hold: string | null;
};

const threadChat = (bot: Bot, thread: Thread): Chat => {
  const main = thread.id === bot.main;
  return {
    bot,
    hold: null,
    kind: main ? "main" : "thread",
    thread,
    title: main ? bot.name : (thread.title ?? "New thread"),
  };
};
const teamChat = (team: Team): Chat => ({
  bot: team,
  hold: team.gone
    ? "You're no longer in this team bot."
    : team.away
      ? "This team bot can't be reached now."
      : null,
  kind: "team",
  thread: team.chat,
  title: team.name,
});

// The bot itself; null until it is known.
export const useBot = () => useEntry<ThreadList>(threadsKey)?.bot ?? null;

// Every conversation, in no order; none until they are known.
export const useChats = (): Chat[] => {
  const list = useEntry<ThreadList>(threadsKey);
  const teams = useEntry<Team[]>(teamsKey);
  return [
    ...(list?.threads.map((thread) => threadChat(list.bot, thread)) ?? []),
    ...(teams?.map(teamChat) ?? []),
  ];
};

// A server stops hearing from the team bots ten minutes after it was last
// asked for them, and can't always hear from one, which is asked more often.
const keepMs = 4 * 60_000;
const lookMs = 10_000;
export const useTeamsFresh = () => {
  const teams = useEntry<Team[]>(teamsKey);
  const any = Boolean(teams?.length);
  const deaf = teams?.some(({ gone, live }) => !gone && !live) ?? false;
  useEffect(() => {
    if (!any) return;
    const timer = setInterval(
      () => {
        if (AppState.currentState === "active") void store.refresh(teamsKey);
      },
      deaf ? lookMs : keepMs,
    );
    return () => clearInterval(timer);
  }, [any, deaf]);
};

// A conversation, with the server running it when the phone reaches that.
export const useChat = (threadId: string) => {
  const { hosts } = useComputers();
  const chat = useChats().find(({ thread }) => thread.id === threadId) ?? null;
  const host = hosts.find(({ id }) => id === chat?.thread.server) ?? null;
  const callHold =
    chat?.hold ??
    (host?.voice
      ? null
      : host
        ? `Set up a voice model on ${host.name} to call.`
        : "Connect to the computer running this thread to call.");
  return { chat, host, callHold };
};

// What a thread is listed with, or every thread's mark until it has an icon.
export const iconOf = ({ icon }: Thread) =>
  icons[icon as IconName] ?? "bubble.left";

// What the bot is doing in a thread, but thinking where the dot on its picture
// says that alone.
export const doingIn = ({ drafts, working }: Thread) =>
  working === thinking && !drafts ? null : working;

// Why a thread's icon can't be changed now.
export const iconHold = (host: Host | null) =>
  host && !host.can?.includes("icons")
    ? `Update Multibot on ${host.name} first.`
    : null;

export const useThreadDetail = (threadId: string) =>
  useEntry<ThreadDetail | null>(threadKey(threadId));

export const useWhiteboardImage = (threadId: string) =>
  useEntry<string | null>(whiteboardKey(threadId));

// The newest message of each thread the user has seen, so the list marks what
// arrived while they were elsewhere.
const seenFile = new File(Paths.document, "seen.json");
let seen = readJson<Record<string, string>>(seenFile, {});
const seenListeners = new Set<() => void>();
export const markSeen = ({ id, last }: Thread) => {
  if (!last || seen[id] === last.id) return;
  seen = { ...seen, [id]: last.id };
  void seenFile.write(JSON.stringify(seen));
  for (const listener of seenListeners) listener();
};
export const useSeen = () =>
  useSyncExternalStore(
    (listener) => {
      seenListeners.add(listener);
      return () => seenListeners.delete(listener);
    },
    () => seen,
  );
