import { DurableObject } from "cloudflare:workers";
import { basename, dirname } from "node:path";

import {
  protocol,
  type ThreadStatus,
  type Command,
  type RunsOn,
} from "@wrkrsh/multibots-runtime";
import { Threads } from "../../src/runtime/threads";
import {
  checkKey,
  claudeModel,
  claudeModelName,
} from "../../src/runtime/claude";
import { features } from "../../src/runtime/features/index";
import {
  largestFile,
  Replica,
  type Copy,
  type Manifests,
} from "../../src/runtime/replica";
import { answerer, router } from "../../src/runtime/route";
import { openWith, sealWith } from "../../src/runtime/sealed";
import {
  apart,
  beat,
  boardName,
  goneStatus,
  urlOf,
  userHeaders,
  type FromCloud,
  type HostEvent,
  type HostInfo,
  type ToCloud,
} from "../../src/shared/peer";
import { storedDisk } from "./disk";
import type { Env } from "./env";
import { home, hookListener, hosted, largest, requestLimit } from "./hosted";
import { json, messageOf, signed, verify } from "./http";
import worker from "./index";
import { endSandbox, sandboxShell } from "./shell";

// Multibot Cloud: a Multibot server on the internet, one Durable Object for
// each user's. It runs the runtime's own code, keeping a copy of every thread as
// any of the user's servers does (src/runtime/replica.ts), and runs them on
// Claude with the user's Anthropic API key. It is asked as a computer is, at
// its own address, with requests signed with the user's pairing code
// (src/shared/peer.ts); each computer keeps a WebSocket open to it, down which
// it asks them, as it can't reach one otherwise.
//
// Nothing runs while nothing happens: a request, a message from a computer or
// an alarm wakes it, when a routine is due or while it runs a thread, and it
// keeps everything in its storage, so one that is stopped, as for a new
// release, goes on from a run's last step. A shell command runs in a sandbox
// of the user's own (./shell.ts), which starts when one is.

// What it was turned on with, sealed.
type Setup = { code: string; key: string; timeZone: string };
// What it needs to answer for itself: its id and address.
type Place = { id: string; address: string };

// What it says it can do (`Host.can`).
const canDo = [...features.map((feature) => feature.name), boardName];
// How long a computer may say nothing, its beats every 25 seconds included.
const quietMs = 75_000;

const name = "Multibot Cloud";

type Link = { socket: WebSocket; info: HostInfo };
type Attached = { hostId: string; since: number; boardText?: boolean };
// Whether a computer's release says things as this cloud's does.
const alike = ({ info }: Link) => info.protocol === protocol;

export class Cloud extends DurableObject<Env> {
  private server: ReturnType<Cloud["serve"]> | null = null;
  private readonly links = new Map<string, Link>();
  // What computers were asked, until they answer.
  private readonly asked = new Map<
    number,
    {
      hostId: string;
      settle: (said: Extract<ToCloud, { answer: number }>) => void;
    }
  >();
  private asks = 0;
  private scheduling = false;
  // It is being turned off: no server any more, it takes no copies, so no
  // computer lets its own go for those here.
  private leaving = false;
  // What turns it on or off, or changes what it was turned on with, one at a
  // time.
  private turn: Promise<unknown> = Promise.resolve();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.setWebSocketAutoResponse(
      new WebSocketRequestResponsePair(beat.ask, beat.answer),
    );
    void ctx.blockConcurrencyWhile(async () => {
      const place = await ctx.storage.get<Place>("place");
      const sealed = await ctx.storage.get<Uint8Array>("setup");
      if (!place || !sealed) return;
      for (const socket of ctx.getWebSockets()) {
        const { hostId } = socket.deserializeAttachment() as Attached;
        const info = await ctx.storage.get<HostInfo>(`host ${hostId}`);
        if (info) this.links.set(hostId, { info, socket });
      }
      await this.open(
        place,
        JSON.parse(openWith(this.sealing(), Buffer.from(sealed))) as Setup,
      );
    });
  }

  private sealing() {
    return Buffer.from(this.env.CLOUD_KEY ?? "", "hex");
  }

  // Serves from what is stored. What a server that stopped without a word had
  // under way, it first takes from the computers as they have it now.
  private async open(place: Place, setup: Setup) {
    const server = this.serve(place, setup);
    this.server = server;
    await server.replica.load();
    await server.threads.load();
    if (!(await this.ctx.storage.get("unsettled"))) return server.begin([]);
    void server.begin(this.servers().map(({ id }) => id));
  }

  // The servers among the computers linked, those of another protocol aside.
  private servers() {
    return [...this.links.values()]
      .filter((link) => link.info.serves && alike(link))
      .map(({ info }) => info);
  }

  // Whether one of a protocol before 8 is among them.
  private earlier(withModel = false) {
    return [...this.links.values()].some(
      ({ info }) => info.server && (!withModel || info.model != null),
    );
  }

  // The runtime of this cloud.
  private serve(place: Place, setup: Setup) {
    const disk = storedDisk(this.ctx.storage, this.sealing());
    const failed = (what: string, error: unknown) =>
      console.error(what, messageOf(error));
    const self = (): HostInfo => ({
      can: canDo,
      cloud: true,
      id: place.id,
      largest,
      model: claudeModelName,
      name,
      os: "Cloud",
      protocol,
      running: threads.running(),
      screen: null,
      serves: !this.leaving,
      voice: null,
    });
    const peers = {
      call: (hostId: string, command: Command) =>
        this.ask(hostId, "/call", command),
      handOn: (hostId: string, command: Command) =>
        this.ask(hostId, "/here", command),
      servers: () => this.servers(),
    };
    const replica: Replica = new Replica({
      dir: home,
      disk,
      fetch: (hostId, threadId, path) =>
        this.ask<Copy | null>(hostId, "/copy", { threadId, largest, path }),
      hostId: place.id,
      largest: (hostId) => (hostId === place.id ? largest : largestFile),
      manifest: (hostId) => this.ask<Manifests>(hostId, "/manifest"),
      merge: (path, older, newer) => threads.merge(path, older, newer),
      onApplied: (threadId, path) => threads.applied(threadId, path),
      onBehind: (_hostId, error) =>
        failed("Could not catch up with a computer.", error),
      send: (hostId, copy, signal) =>
        this.ask(hostId, "/replicate", copy, signal),
      servers: () => peers.servers().map(({ id }) => id),
    });
    const threads: Threads = new Threads({
      ...hosted,
      ask: (command) => route(command),
      disk,
      earlier: (withModel) => this.earlier(withModel),
      hostId: place.id,
      hostName: name,
      models: () => [
        {
          model: () =>
            claudeModel(setup.key, this.env.ANTHROPIC_URL, setup.timeZone),
          name: "Claude",
        },
      ],
      onChange: (threadId, extra) => {
        this.tell({ threadId, ...extra });
        if (extra?.boardText === undefined) this.later();
      },
      onError: (_threadId, error) => failed("Changing a thread failed.", error),
      onRunning: () => {
        this.tell({ host: self() });
        this.later();
      },
      reach: `Your shell runs in a Linux machine in the cloud that is yours alone and sleeps while you don't use it, where you may install what you need. A file over ${largest / (1024 * 1024)} MB stays there, out of your library. From here you can't reach the user's computers, their screens or their browser: a run on one of them can.`,
      // This very Worker, which it can't reach by its address.
      relay: (path, init) => {
        const request = new Request(new URL(path, urlOf(place.address)), init);
        // What it is limited by, as computers are by theirs.
        request.headers.set("cf-connecting-ip", place.id);
        return worker.fetch(
          request as Parameters<typeof worker.fetch>[0],
          this.env,
        );
      },
      replica,
      servers: () => [
        {
          can: canDo,
          cloud: true,
          id: place.id,
          name,
          ready: true,
          running: threads.running(),
        },
        ...peers.servers().map((server) => ({
          can: server.can ?? [],
          cloud: false,
          id: server.id,
          name: server.name,
          ready: server.model !== null,
          running: server.running,
        })),
      ],
      shell: sandboxShell(this.ctx, this.env, disk, largest, (folder) =>
        replica.has(basename(dirname(folder)), "bot.json"),
      ),
      timeZone: () => setup.timeZone,
      asUser: (request) => userHeaders(place.address, setup.code, request),
      webhooks: this.hooks.webhooks,
    });
    const route = router({
      threads: () => threads,
      computer: () => null,
      hostId: place.id,
      imessage: () => null,
      peers,
      replica,
    });
    return {
      answer: answerer({ handle: route, replica }),
      // Goes on with the threads, once it has what these computers have.
      begin: async (linked: string[]) => {
        await Promise.all(linked.map((hostId) => replica.meet(hostId)));
        threads.start();
        this.later();
      },
      threads,
      place,
      replica,
      self,
      setup,
    };
  }

  private inTurn<T>(work: () => Promise<T>) {
    const done = this.turn.then(work);
    this.turn = done.catch(() => {});
    return done;
  }

  // Turns this cloud on, or gives the one the user has another key. Alone, it
  // makes the user's bot.
  turnOn(place: Place, setup: Setup, alone: boolean) {
    return this.inTurn(async () => {
      const answer = await this.claim(place, setup);
      if (alone && !answer.error) await this.server!.threads.welcome();
      return answer;
    });
  }

  private async claim(place: Place, setup: Setup): Promise<{ error?: string }> {
    const before = this.server?.setup;
    if (before && before.code !== setup.code)
      return {
        error:
          "That invite is in use. Copy the pairing code from a computer that uses it, or turn Multibot Cloud off there first.",
      };
    try {
      await checkKey(setup.key, this.env.ANTHROPIC_URL);
    } catch (error) {
      return { error: messageOf(error) };
    }
    if (this.server) {
      Object.assign(this.server.setup, setup);
      await this.save(this.server.setup);
      return {};
    }
    await this.ctx.storage.put("place", place);
    await this.save(setup);
    await this.open(place, setup);
    return {};
  }

  private async save(setup: Setup) {
    await this.ctx.storage.put(
      "setup",
      new Uint8Array(sealWith(this.sealing(), JSON.stringify(setup))),
    );
  }

  // Whether it is a cloud some user turned on.
  on() {
    return this.server !== null;
  }

  // Whether a request is the user's: signed with their pairing code, for this
  // cloud, just now. Gives its signature.
  signed(request: Parameters<typeof verify>[2]) {
    if (!this.server) return null;
    const { place, setup } = this.server;
    return verify(setup.code, place.address, request);
  }

  // A computer's request, its path from "/openbots" on.
  override async fetch(request: Request) {
    const { server } = this;
    if (!server) return new Response(null, { status: goneStatus });
    const url = new URL(request.url);
    const path = url.pathname.replace(/^\/cloud\/[^/]+/, "");
    const from = await signed(
      request,
      server.setup.code,
      server.place.address,
      path,
      requestLimit,
    );
    if (!from) return new Response(null, { status: 401 });
    const { body, proof } = from;
    this.sweep();
    if (path === "/openbots") return json(200, server.self(), proof);
    if (path === "/openbots/link") {
      if (request.headers.get("upgrade")?.toLowerCase() !== "websocket")
        return json(400, null, proof);
      const { 0: client, 1: socket } = new WebSocketPair();
      this.ctx.acceptWebSocket(socket);
      socket.serializeAttachment({
        hostId: "",
        boardText: request.headers.get("x-openbots-board-text") === "1",
        since: Date.now(),
      } satisfies Attached);
      return new Response(null, { status: 101, webSocket: client });
    }
    try {
      const what = path.slice("/openbots".length);
      const why = apart(what, request.headers.get("x-openbots-protocol"));
      if (why) throw new Error(why);
      const asked = body ? (JSON.parse(body) as unknown) : undefined;
      const result = await this.answer(what, asked);
      return json(200, { result: result ?? null }, proof);
    } catch (error) {
      return json(500, { error: messageOf(error) }, proof);
    } finally {
      this.later();
    }
  }

  private async answer(path: string, body: unknown) {
    const server = this.server!;
    // For another computer, which the one asking doesn't reach itself.
    const [, hostId, rest] = /^\/to\/([^/]+)(\/.+)$/.exec(path) ?? [];
    if (hostId && rest) return this.ask(hostId, rest, body);
    if (path === "/code" || path === "/key")
      return this.inTurn(async () => {
        const { setup } = this.server ?? {};
        if (!setup) throw new Error("Multibot Cloud was turned off.");
        if (path === "/key") {
          const { key } = body as { key: string };
          await checkKey(key, this.env.ANTHROPIC_URL);
          setup.key = key;
          await this.save(setup);
          return null;
        }
        setup.code = (body as { code: string }).code;
        await this.save(setup);
        // Each computer comes back once it has the new code.
        for (const [hostId, { socket }] of [...this.links]) {
          this.drop(hostId);
          socket.close(1000, "The pairing code changed.");
        }
        return null;
      });
    if (path === "/off") return this.inTurn(() => this.turnOff());
    if (this.leaving && path === "/replicate")
      throw new Error("Multibot Cloud is being turned off.");
    return server.answer(path, body);
  }

  // Forgets everything once one of the user's servers has every thread, none
  // set to run here any more. When that fails, it goes on as it was.
  private async turnOff() {
    if (!this.server) return null;
    const { threads, place, replica, setup } = this.server;
    if (!this.servers().length)
      throw new Error(
        "Turn on server mode on one of your computers first, so it keeps your threads.",
      );
    const runOn = (threadId: string, runsOn: RunsOn | null) =>
      this.server!.answer("/call", {
        threadId,
        runsOn,
        type: "thread.update",
      } satisfies Command);
    const hand = async () => {
      for (let pass = 0; pass < 3; pass += 1)
        for (const { id } of this.servers())
          if ((await replica.hand(id).catch(() => null))?.size === 0) return;
      throw new Error(
        "None of your computers took every thread. Try again in a moment.",
      );
    };
    const pinned: [string, RunsOn][] = [];
    try {
      for (const threadId of replica.ids()) {
        const got = (await threads.handle({
          threadId,
          type: "thread.get",
        })) as {
          thread: { runsOn?: RunsOn | null };
        } | null;
        const runsOn = got?.thread.runsOn;
        if (runsOn?.id !== place.id) continue;
        await runOn(threadId, null);
        pinned.push([threadId, runsOn]);
      }
      await threads.close();
      this.leaving = true;
      this.tell({ host: this.server.self() });
      await hand();
      await endSandbox(this.ctx, this.env).catch((error: unknown) => {
        console.error("A sandbox wasn't deleted.", messageOf(error));
        throw new Error(
          "The cloud's Linux machine couldn't be deleted. Try again in a moment.",
        );
      });
      // One that took them still has them.
      await hand();
    } catch (error) {
      this.leaving = false;
      // What the computers did meanwhile is taken first.
      await this.ctx.storage.put("unsettled", true);
      await this.open(place, setup);
      this.tell({ host: this.server.self() });
      for (const [threadId, runsOn] of pinned)
        await runOn(threadId, runsOn).catch((failure: unknown) => {
          console.error(
            "Could not restore a thread's server.",
            messageOf(failure),
          );
        });
      throw error;
    }
    this.server = null;
    this.leaving = false;
    await this.ctx.storage.deleteAll();
    for (const { socket } of this.links.values())
      socket.close(1000, "Multibot Cloud was turned off.");
    this.links.clear();
    return null;
  }

  // Asks a computer what it would be asked at a path.
  private ask<T>(
    hostId: string,
    path: string,
    body?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
    const link = this.links.get(hostId);
    if (!link) return Promise.reject(new Error("That computer is offline."));
    const ask = (this.asks += 1);
    return new Promise<T>((done, fail) => {
      const end = () => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", stop);
        this.asked.delete(ask);
      };
      const stop = () => {
        end();
        fail(new Error("That computer didn't answer."));
      };
      // Also what keeps this object from sleeping until the answer.
      const timer = setTimeout(stop, 300_000);
      signal?.addEventListener("abort", stop, { once: true });
      if (signal?.aborted) return stop();
      this.asked.set(ask, {
        hostId,
        settle: (said) => {
          end();
          if (said.error === undefined) done(said.result as T);
          else fail(new Error(said.error));
        },
      });
      this.say(link.socket, { ask, body, path });
    });
  }

  private say(socket: WebSocket, said: FromCloud) {
    try {
      socket.send(JSON.stringify(said));
    } catch {
      // Closing: its close says so.
    }
  }

  // Tells the computers what happened here, or on another of them.
  private tell(event: HostEvent, from = this.server?.place.id ?? "") {
    for (const [hostId, link] of this.links) {
      if (hostId === from || !("host" in event || alike(link))) continue;
      if (
        "boardText" in event &&
        !(link.socket.deserializeAttachment() as Attached)?.boardText
      )
        continue;
      this.say(link.socket, { event, from });
    }
  }

  override async webSocketMessage(
    socket: WebSocket,
    message: string | ArrayBuffer,
  ) {
    const { server } = this;
    if (!server) return socket.close(1000, "Multibot Cloud was turned off.");
    const said = JSON.parse(String(message)) as ToCloud;
    if ("answer" in said) {
      this.asked.get(said.answer)?.settle(said);
      return;
    }
    const { event } = said;
    if ("host" in event) await this.linked(socket, event.host);
    else {
      const { hostId } = socket.deserializeAttachment() as Attached;
      const link = this.links.get(hostId);
      if (link?.socket !== socket || !alike(link)) return;
      if (event.status && event.threadId)
        server.threads.hear(hostId, event.threadId, event.status);
      this.tell(event, hostId);
    }
    this.later();
  }

  // A computer says what it is, first as it links.
  private async linked(socket: WebSocket, info: HostInfo) {
    const { threads, place, replica } = this.server!;
    const attached = socket.deserializeAttachment() as Attached;
    if (attached.hostId && attached.hostId !== info.id) return;
    const before = this.links.get(info.id);
    const fresh = before?.socket !== socket;
    const link = { info, socket };
    this.links.set(info.id, link);
    this.ctx.storage.put(`host ${info.id}`, info);
    if (fresh) {
      socket.serializeAttachment({ ...attached, hostId: info.id });
      before?.socket.close(1000, "This computer linked again.");
      for (const [hostId, link] of this.links)
        if (hostId !== info.id)
          this.say(socket, { event: { host: link.info }, from: hostId });
      const statuses: {
        from: string;
        threadId: string;
        status: ThreadStatus;
      }[] = [
        ...threads
          .statuses()
          .map(([threadId, status]) => ({ threadId, from: place.id, status })),
        ...threads.told(),
      ];
      if (alike(link))
        for (const { from, ...event } of statuses)
          this.say(socket, { event, from });
    }
    this.tell({ host: info }, info.id);
    if (fresh && info.serves && alike(link)) await replica.meet(info.id);
    threads.serversChanged();
  }

  // A computer went away.
  private drop(hostId: string) {
    if (!this.links.delete(hostId)) return;
    for (const [id, { hostId: of, settle }] of [...this.asked])
      if (of === hostId)
        settle({ answer: id, error: "That computer went offline." });
    for (const { socket } of this.links.values())
      this.say(socket, { gone: hostId });
    this.server?.threads.serversChanged();
    this.later();
  }

  // Those whose beats stopped without their connection closing, as when one
  // slept, are gone too.
  private sweep() {
    for (const [hostId, { socket }] of [...this.links]) {
      const { since } = socket.deserializeAttachment() as Attached;
      const heard = this.ctx.getWebSocketAutoResponseTimestamp(socket);
      if (Date.now() - Math.max(since, heard?.getTime() ?? 0) < quietMs)
        continue;
      this.drop(hostId);
      socket.close(1000, "This computer went quiet.");
    }
  }

  override webSocketClose(socket: WebSocket) {
    const { hostId } = socket.deserializeAttachment() as Attached;
    if (this.links.get(hostId)?.socket === socket) this.drop(hostId);
  }

  override webSocketError(socket: WebSocket) {
    this.webSocketClose(socket);
  }

  private readonly hooks = hookListener(this.ctx, this.env, {
    later: () => this.later(),
    of: () => ({ id: this.server!.place.id }),
    registered: (routineId, saved) =>
      this.server?.threads.registered(routineId, saved),
  });

  // A request to a webhook this cloud listens to, settling once it is kept;
  // false once the cloud was turned off.
  async called(
    routineId: string,
    listen: string,
    request: {
      at: number;
      body: string;
      id: number;
      headers: { [name: string]: string } | null;
    },
  ) {
    if (!this.server) return false;
    const { at, body, headers, id } = request;
    await this.server.threads.webhookCalled(
      routineId,
      listen,
      body,
      at,
      id,
      headers,
    );
    this.later();
    return true;
  }

  override async alarm() {
    const { server } = this;
    if (!server) return;
    this.sweep();
    server.threads.tick();
    this.hooks.tick();
    await this.schedule();
  }

  // Looks, once what is happening now is done, at when to wake next.
  private later() {
    if (this.scheduling) return;
    this.scheduling = true;
    setTimeout(() => {
      this.scheduling = false;
      void this.schedule();
    }, 0);
  }

  private async schedule() {
    const { server } = this;
    if (!server) return;
    const now = Date.now();
    const { storage } = this.ctx;
    const pending = server.replica.pending();
    const unsettled = pending || !server.threads.idle();
    if (unsettled !== Boolean(await storage.get("unsettled")))
      await (unsettled
        ? storage.put("unsettled", true)
        : storage.delete("unsettled"));
    const due = await server.threads.next(now);
    const next = Math.min(
      due ?? Infinity,
      pending ? now + 15_000 : Infinity,
      this.hooks.next() ?? Infinity,
    );
    const set = await storage.getAlarm();
    if (next === Infinity) {
      if (set !== null) await storage.deleteAlarm();
    } else if (set === null || Math.abs(set - next) > 5_000)
      await storage.setAlarm(next);
  }
}
