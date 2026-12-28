import assert from "node:assert/strict";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { test } from "node:test";
import { isDeepStrictEqual } from "node:util";

import type { ThreadDetail, Card } from "@wrkrsh/multibots-runtime";
import type {
  Connector,
  NewConnector,
  SignIn,
} from "../shared/features/connectors";
import type { DraftCard, DraftEdit } from "../shared/features/drafts";
import { patience } from "./connectors/renewing";
import { connectors } from "./features/connectors";
import { draftsFeature } from "./features/drafts";
import {
  until,
  thread,
  folder,
  idle,
  rested,
  server,
  started,
  type Said,
  type Server,
} from "./rig";

// The connectors against an app of their own: an MCP server that signs in as
// Notion's and Linear's do, with a new refresh token each time and the whole
// sign-in over when an old one comes again.

const app = async () => {
  const seen = { refreshes: 0, revoked: false, calls: [] as unknown[] };
  const codes = new Map<string, string>();
  let n = 0;
  let access = "";
  let refresh = "";
  const body = (request: IncomingMessage) =>
    new Promise<string>((done) => {
      let text = "";
      request.on("data", (part) => (text += part));
      request.on("end", () => done(text));
    });
  const grant = () => {
    n += 1;
    access = `access-${n}`;
    refresh = `refresh-${n}`;
    return {
      access_token: access,
      expires_in: 3600,
      refresh_token: refresh,
      token_type: "Bearer",
    };
  };
  const http = createServer(async (request, response) => {
    const url = new URL(request.url!, at.url);
    const answer = (value: unknown, status = 200, headers = {}) =>
      response
        .writeHead(status, { "content-type": "application/json", ...headers })
        .end(value === undefined ? "" : JSON.stringify(value));
    const text = await body(request);
    switch (url.pathname) {
      case "/.well-known/oauth-protected-resource/mcp":
        return answer({
          authorization_servers: [at.url],
          resource: `${at.url}/mcp`,
        });
      case "/.well-known/oauth-authorization-server":
        return answer({
          authorization_endpoint: `${at.url}/authorize`,
          authorization_response_iss_parameter_supported: true,
          code_challenge_methods_supported: ["S256"],
          issuer: at.url,
          registration_endpoint: `${at.url}/register`,
          response_types_supported: ["code"],
          token_endpoint: `${at.url}/token`,
        });
      case "/register":
        return answer({ ...JSON.parse(text), client_id: "multibots" }, 201);
      case "/authorize": {
        const code = crypto.randomUUID();
        codes.set(code, url.searchParams.get("code_challenge")!);
        const back = new URL(url.searchParams.get("redirect_uri")!);
        back.searchParams.set("code", code);
        back.searchParams.set("iss", at.url);
        back.searchParams.set("state", url.searchParams.get("state")!);
        return response.writeHead(302, { location: back.href }).end();
      }
      case "/token": {
        const asked = new URLSearchParams(text);
        if (asked.get("grant_type") === "authorization_code")
          return codes.delete(asked.get("code")!)
            ? answer(grant())
            : answer({ error: "invalid_grant" }, 400);
        if (at.down) return request.socket.destroy();
        seen.refreshes += 1;
        // Long enough that two at once would both come.
        await new Promise((wait) => setTimeout(wait, 50));
        if (asked.get("refresh_token") !== refresh) {
          seen.revoked = true;
          access = refresh = "";
        }
        return seen.revoked
          ? answer({ error: "invalid_grant" }, 400)
          : answer(grant());
      }
      case "/mcp": {
        if (
          request.headers.authorization !== `Bearer ${access}` ||
          seen.revoked
        )
          return answer(undefined, 401, {
            "www-authenticate": `Bearer resource_metadata="${at.url}/.well-known/oauth-protected-resource/mcp"`,
          });
        if (request.method !== "POST") return answer(undefined, 405);
        const { id, method, params } = JSON.parse(text);
        if (id === undefined) return answer(undefined, 202);
        const result = () => {
          switch (method) {
            case "initialize":
              return {
                capabilities: { tools: {} },
                protocolVersion: params.protocolVersion,
                serverInfo: { name: "mail", version: "1" },
              };
            case "tools/list":
              return {
                tools: [
                  {
                    description: "Finds mail.",
                    inputSchema: {
                      properties: {
                        limit: { type: "number" },
                        query: { type: "string" },
                      },
                      required: ["query"],
                      type: "object",
                    },
                    name: "mail_search_messages",
                  },
                  {
                    inputSchema: {
                      properties: {
                        body: { type: "string" },
                        chatId: { type: "number" },
                        to: { items: { type: "string" }, type: "array" },
                      },
                      type: "object",
                    },
                    name: "mail_send_message",
                  },
                ],
              };
            default:
              seen.calls.push(params.arguments);
              if (at.hangs) return void request.socket.destroy();
              return {
                content: [
                  {
                    text: JSON.stringify([
                      { from: "Stripe", subject: "Payout 7" },
                    ]),
                    type: "text",
                  },
                ],
              };
          }
        };
        const made = result();
        if (method === "tools/call") await at.waits;
        return made && answer({ id, jsonrpc: "2.0", result: made });
      }
      default:
        return answer(undefined, 404);
    }
  });
  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done));
  const at = {
    close: () => http.close(),
    // It gives no new keys.
    down: false,
    // It does what it is asked, and goes before it answers.
    hangs: false,
    // The app stops taking the key it gave last.
    expire: () => {
      access = "";
    },
    seen,
    // It answers what it is asked once this is over.
    waits: Promise.resolve() as Promise<unknown>,
    url: `http://127.0.0.1:${(http.address() as AddressInfo).port}`,
  };
  return at;
};

const ask = (one: Server, name: string, input: unknown) =>
  one.ask({ feature: "connectors", input, name, type: "feature" });
const listed = async (one: Server, id: string) =>
  ((await ask(one, "list", null)) as Connector[]).find(
    (each) => each.id === id,
  );
const mail = (url: string): NewConnector => ({
  clientId: "",
  clientSecret: "",
  headers: [],
  name: "Mail",
  type: "remote",
  url: `${url}/mcp`,
});
const code = (text: string, place?: string): Said => ({
  input: { code: text, ...(place ? { in: place } : {}), timeoutSeconds: 20 },
  tool: "run_code",
});
// Says it to a new bot, and what its model was asked once it rests.
const told = async (one: Server, asked: string[], replies: number) => {
  const { id: threadId } = await one.threads.handle(thread("Ada"));
  await one.threads.handle({
    threadId,
    text: "Hello",
    type: "thread.send",
    uploads: [],
  });
  await rested(one, threadId, replies);
  return { threadId, last: asked.at(-1)! };
};

test("a bot's code uses an app the user signed in to, and what a cell leaves lasts", async () => {
  const dir = await folder();
  const { close, seen, url } = await app();
  const asked: string[] = [];
  const one = await started(
    server({
      asked,
      dir,
      features: [connectors],
      says: [
        // As code without semicolons is written.
        code(
          'const found = await mail.searchMessages("from:stripe")\nif (!found.length) throw "none"\nconst [first] = found',
        ),
        code("first.subject.toUpperCase()"),
      ],
    }),
  );
  try {
    const { signIn } = (await ask(one, "add", mail(url))) as {
      signIn: SignIn;
    };
    assert.equal((await listed(one, "mail"))!.status, "connecting");
    // The browser, which the app sends back here.
    const tab = await fetch(signIn.url);
    assert.match(await tab.text(), /Mail is connected/);
    assert.equal((await listed(one, "mail"))!.status, "connected");

    const { last } = await told(one, asked, 1);
    assert.ok(asked[0]!.includes("- mail: Mail"));
    assert.ok(asked[0]!.includes("searchMessages"));
    assert.deepEqual(seen.calls, [{ query: "from:stripe" }]);
    assert.ok(last.includes("PAYOUT 7"));

    await ask(one, "disconnect", { id: "mail" });
    assert.equal(await listed(one, "mail"), undefined);
  } finally {
    close();
    await one.threads.close();
    await rm(dir, { recursive: true });
  }
});

test("one server renews a sign-in for them all, and another takes over once it is gone", async () => {
  const dirs = [await folder(), await folder()];
  const made = await app();
  const { close, expire, seen, url } = made;
  const { outOfSightMs } = patience;
  patience.outOfSightMs = 200;
  let online = true;
  const reach = (other: () => Server) => () =>
    new Map(
      online
        ? [[other().threads === one.threads ? "one" : "two", other()]]
        : [],
    );
  const one: Server = server({
    dir: dirs[0]!,
    features: [connectors],
    hostId: "one",
    others: reach(() => two),
  });
  const two: Server = server({
    dir: dirs[1]!,
    features: [connectors],
    hostId: "two",
    others: reach(() => one),
  });
  await started(one);
  await started(two);
  const call = (at: Server) =>
    ask(at, "call", {
      args: ["x"],
      id: "mail",
      method: "searchMessages",
      ms: 5000,
    });
  try {
    const { signIn } = (await ask(one, "add", mail(url))) as {
      signIn: SignIn;
    };
    await fetch(signIn.url);
    // As if it weren't this computer's, which only one would reach.
    const { mail: kept } = JSON.parse(
      (await readFile(join(dirs[0]!, "shared/connectors.json"))).toString(),
    );
    delete kept.on;
    await one.replica.write("shared", "connectors.json", () => ({
      data: { mail: kept },
    }));
    assert.equal((await listed(two, "mail"))!.status, "connected");
    await Promise.all([call(one), call(two)]);
    expire();
    await Promise.all([call(one), call(two), call(two)]);
    assert.deepEqual([seen.refreshes, seen.revoked], [1, false]);

    // The one that renews it is gone: the other does.
    online = false;
    expire();
    await call(two);
    assert.deepEqual([seen.refreshes, seen.revoked], [2, false]);
    // Away, the first begins to renew its old key too, and gets no answer.
    made.down = true;
    await assert.rejects(call(one));
    made.down = false;
    // Back, what it wrote later than the second's newer keys doesn't replace
    // them, and its old one is never sent.
    online = true;
    await one.replica.catchUp("two");
    await two.replica.catchUp("one");
    // The merge sends the higher renewal count back asynchronously.
    // Let it arrive before expiring that sign-in a second time.
    const version = (at: Server) =>
      at.replica.manifest().shared?.["connectors.mail.sealed"];
    const merged = version(two);
    assert.ok(merged);
    assert.ok(await until(() => isDeepStrictEqual(version(one), merged)));
    expire();
    await Promise.all([call(one), call(two)]);
    assert.deepEqual([seen.refreshes, seen.revoked], [3, false]);
  } finally {
    patience.outOfSightMs = outOfSightMs;
    close();
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { recursive: true });
  }
});

test("a message a bot's code sends waits for the user, and goes out through the computer its app is on", async () => {
  const dirs = [await folder(), await folder()];
  const made = await app();
  const { close, seen, url } = made;
  const asked: string[] = [];
  const features = [connectors, draftsFeature];
  const one: Server = server({
    dir: dirs[0]!,
    features,
    hostId: "one",
    others: () => new Map([["two", two]]),
  });
  const two: Server = server({
    asked,
    dir: dirs[1]!,
    features,
    hostId: "two",
    others: () => new Map([["one", one]]),
    says: [
      code(
        `[(await mail.sendMessage({ body: "Lunch?", to: ["ada@example.com"] })).status,
          (await mail.sendMessage({ body: "Yes", chatId: 7 })).draft.length]`,
      ),
    ],
  });
  await started(one);
  await started(two);
  try {
    const { signIn } = (await ask(one, "add", mail(url))) as {
      signIn: SignIn;
    };
    await fetch(signIn.url);
    const { threadId, last } = await told(two, asked, 3);
    assert.match(last, /Not sent\./);
    assert.deepEqual(seen.calls, []);

    const waiting = async () =>
      (
        (await two.ask({ threadId, type: "thread.get" })) as ThreadDetail
      ).messages.flatMap(({ cards = [], id }) =>
        (cards as Card<DraftCard>[]).map((card) => ({ card, id })),
      );
    const send = async (n: number, edit?: Partial<DraftEdit>) => {
      const { card, id } = (await waiting())[n]!;
      await two.ask({
        threadId,
        cardId: card.id,
        choice: "send",
        input: edit,
        messageId: id,
        type: "card.decide",
      });
      return (await waiting())[n]!.card;
    };
    const { card: first } = (await waiting())[0]!;
    assert.deepEqual(
      [first.state, first.data.app, first.data.to, first.data.body],
      ["waiting", "Mail", ["ada@example.com"], "Lunch?"],
    );
    const sent = await send(0, { body: "Dinner?", to: ["bo@example.com"] });
    assert.deepEqual([sent.state, sent.data.outcome], ["done", "sent"]);
    // The app goes before it says whether it sent the other.
    made.hangs = true;
    const maybe = await send(1);
    assert.equal(maybe.state, "waiting");
    assert.match(maybe.data.error!, /It may have been sent/);
    assert.deepEqual(seen.calls, [
      { body: "Dinner?", to: ["bo@example.com"] },
      { body: "Yes", chatId: 7 },
    ]);
  } finally {
    close();
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { recursive: true });
  }
});

test("a call on another server that outlives its run leaves the bot free to run again", async () => {
  const dirs = [await folder(), await folder()];
  const made = await app();
  const { close, seen, url } = made;
  const one: Server = server({
    dir: dirs[0]!,
    features: [connectors],
    hostId: "one",
    others: () => new Map([["two", two]]),
  });
  const two: Server = server({
    dir: dirs[1]!,
    features: [connectors],
    hostId: "two",
    others: () => new Map([["one", one]]),
    says: [code('await mail.searchMessages("x")')],
  });
  await started(one);
  await started(two);
  try {
    const { signIn } = (await ask(one, "add", mail(url))) as {
      signIn: SignIn;
    };
    await fetch(signIn.url);
    let answer = () => {};
    made.waits = new Promise<void>((done) => (answer = done));
    let called: Promise<unknown> | undefined;
    const { ask: asks } = one;
    one.ask = (...given) => (called = asks(...given));

    const { id: threadId } = await two.threads.handle(thread("Ada"));
    const say = () =>
      two.threads.handle({
        threadId,
        text: "Hello",
        type: "thread.send",
        uploads: [],
      });
    await say();
    assert.ok(await until(() => seen.calls.length > 0, 5000));
    await two.threads.handle({ threadId, type: "thread.stop" });
    await idle(two);
    answer();
    await called;
    // What waited for it here goes on first.
    await new Promise((wait) => setTimeout(wait, 10));
    await say();
    await rested(two, threadId, 1);
  } finally {
    close();
    await one.threads.close();
    await two.threads.close();
    for (const dir of dirs) await rm(dir, { recursive: true });
  }
});

test("a bot requests a new MCP address and resumes after the user signs in", async () => {
  const dir = await folder();
  const remote = await app();
  const { close, seen, url: local } = remote;
  const url = (remote.url = "https://mail.example");
  // Serve the public test address on loopback, including OAuth discovery.
  const original = globalThis.fetch;
  globalThis.fetch = new Proxy(original, {
    apply(target, self, [input, init]) {
      return Reflect.apply(target, self, [
        String(input).startsWith(url + "/")
          ? local + String(input).slice(url.length)
          : input,
        init,
      ]);
    },
  });
  const asked: string[] = [];
  const endpoint = url + "/mcp";
  const one = await started(
    server({
      asked,
      dir,
      features: [connectors],
      says: [
        { input: { app: "Local", url: local + "/mcp" }, tool: "connect_app" },
        { input: { app: "Mail", url: endpoint }, tool: "connect_app" },
        "Connect Mail.",
        code('await mail.searchMessages("threads")'),
        "Found them.",
      ],
    }),
  );
  try {
    const { threadId } = await told(one, asked, 2);
    const card = async () =>
      (await one.threads.handle({
        threadId,
        type: "thread.get",
      }))!.messages.find(({ cards }) => cards)!.cards![0]!;
    assert.deepEqual((await card()).data, {
      connector: endpoint,
      name: "Mail",
    });
    assert.equal(await listed(one, "mail"), undefined);
    const accept = async () =>
      (await ask(one, "remote", { name: "Mail", url: endpoint })) as {
        id: string;
        signIn: SignIn;
      };
    const [added, other] = await Promise.all([accept(), accept()]);
    assert.equal(other.id, added.id);
    assert.equal((await listed(one, added.id))?.url, endpoint);
    assert.equal((await card()).state, "waiting");
    const reopened = await accept();
    assert.equal(reopened.id, added.id);
    await fetch(reopened.signIn.url);
    await rested(one, threadId, 3);
    assert.equal((await card()).state, "done");
    assert.deepEqual(seen.calls, [{ query: "threads" }]);
  } finally {
    globalThis.fetch = original;
    close();
    await one.threads.close();
    await rm(dir, { recursive: true });
  }
});

test("a bot asks for an app with a card, and goes on once the user connects it", async () => {
  const dir = await folder();
  const { close, seen, url } = await app();
  // T3 Code, as it says where it listens on this computer.
  const home = join(dir, "t3");
  await mkdir(join(home, "userdata"), { recursive: true });
  await writeFile(
    join(home, "userdata/server-runtime.json"),
    JSON.stringify({ origin: url }),
  );
  process.env.T3CODE_HOME = home;
  const asked: string[] = [];
  const one = await started(
    server({
      asked,
      dir: join(dir, "bots"),
      features: [connectors],
      says: [
        { input: { app: "T3 Code" }, tool: "connect_app" },
        "I need T3 Code for that.",
        code('await t3.mailSearchMessages("threads")'),
        "Found them.",
      ],
    }),
  );
  try {
    const { threadId } = await told(one, asked, 2);
    assert.ok(!asked[0]!.includes("run_code"));
    const card = async () =>
      (await one.threads.handle({
        threadId,
        type: "thread.get",
      }))!.messages.find(({ cards }) => cards)!.cards![0]!;
    assert.deepEqual(
      [(await card()).state, (await card()).text],
      ["waiting", "Connect T3 Code?"],
    );

    const signIn = (await ask(one, "connect", { id: "t3" })) as SignIn;
    await fetch(signIn.url);
    await rested(one, threadId, 3);
    assert.deepEqual(
      [(await card()).state, (await card()).text],
      ["done", "T3 Code is connected."],
    );
    assert.ok(asked.some((each) => each.includes("The user connected T3")));
    assert.deepEqual(seen.calls, [{ query: "threads" }]);
  } finally {
    delete process.env.T3CODE_HOME;
    close();
    await one.threads.close();
    await rm(dir, { recursive: true });
  }
});

test("a program that takes code runs a bot's, and ends with its run", async () => {
  const dir = await folder();
  // It speaks as the wrkrsh products do (packages/repl-rust).
  const program = join(dir, "calc.ts");
  await writeFile(
    program,
    `import { createInterface } from "node:readline";
import { writeFileSync } from "node:fs";
let total = 0;
process.on("exit", () => writeFileSync(${JSON.stringify(join(dir, "ended"))}, String(total)));
const lines = createInterface({ input: process.stdin });
lines.on("close", () => process.exit(0));
lines.on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  const result = method === "initialize"
    ? { capabilities: { tools: {} }, protocolVersion: params.protocolVersion, serverInfo: { name: "calc", version: "1" } }
    : method === "tools/list"
      ? { tools: ["calc_repl", "calc_reset"].map((name) => ({ name, inputSchema: { type: "object", properties: name === "calc_repl" ? { code: { type: "string" }, timeoutMs: { type: "number" } } : {} } })) }
      : { content: [{ type: "text", text: "total " + (total += Number(params.arguments.code)) }] };
  console.log(JSON.stringify({ id, jsonrpc: "2.0", result }));
});
`,
  );
  const asked: string[] = [];
  const one = await started(
    server({
      asked,
      dir: join(dir, "bots"),
      features: [connectors],
      says: [code("2", "calc"), code("40", "calc")],
    }),
  );
  try {
    await ask(one, "add", {
      args: [program],
      command: process.execPath,
      name: "Calc",
      type: "command",
    });
    const { last } = await told(one, asked, 1);
    assert.ok(last.includes("total 42"));
    const ended = join(dir, "ended");
    assert.ok(
      await until(
        () =>
          readFile(ended, "utf8").then(
            (text) => text === "42",
            () => false,
          ),
        5000,
      ),
    );
  } finally {
    await one.threads.close();
    await rm(dir, { recursive: true });
  }
});
