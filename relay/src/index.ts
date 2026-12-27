import { isSender } from "@wrkrsh/webhooks";

import { codeLength } from "../../src/shared/peer";
import type { Env } from "./env";
import { requestLimit } from "./hosted";
import {
  answer,
  bearer,
  bodyLimit,
  cloudOf,
  invitesIn,
  json,
  readBody,
  sha256,
} from "./http";
import { mail } from "./mail";
import { answerPage } from "./pages";
import { teamRequest } from "./team";

export { Cloud } from "./cloud";
export { Hook } from "./hook";
export { Allowance, Mailbox } from "./mailbox";
export { Page } from "./pages";
export { Team } from "./team";
export { Template } from "./template";

// Webhooks for Multibot, which has no server: a sender POSTs to a webhook's
// URL here, and the relay holds each request until the computer whose bot it
// wakes takes it over a WebSocket, so none is lost while that computer
// sleeps. There are no accounts. Each webhook is a Durable Object named by
// its id, the first half of the SHA-256 of a secret only its computer holds,
// so only that computer registers it, listens to it and deletes it. The
// relay keeps which sender calls it and the secret that sender proves itself
// with (@wrkrsh/webhooks), so it answers a sender's own checks itself.
//
// POST /<id>    A sender's request, with a body of at most 64 KiB: 202 once
//               held; 200 with the answer to a sender's check (Slack's URL
//               challenge, GitHub's ping); 401 when it is not the sender's
//               or the sender's secret is not given yet; 404 for no such
//               webhook; 413 for a larger body; and 429 past 30 a minute or
//               when 100 requests or 1 MiB are held.
// GET /<id>     A WebSocket, with Authorization: Bearer <secret>, X-Sender
//               and, once it is known, X-Secret: the sender's secret. It
//               registers the webhook, or changes its sender, then sends
//               each request held as {"id", "at", "body", "headers"}, oldest
//               first, with its headers but for how it came here and what
//               proves who sent it, except a Standard Webhooks sender's
//               signature, for the computer to check again, and each new one
//               as it comes; each stays held until the computer answers
//               {"ack": id}, for 7 days at most. "ping" is answered "pong".
//               A new listener replaces the one before.
// DELETE /<id>  Authorization: Bearer <secret>: 204, the webhook and what it
//               held forgotten.
//
// POST /cloud   Turns a user's Multibot Cloud on (./cloud.ts), with {"code",
//               "invite", "key", "timeZone"}: 200 with {"address"}, where
//               their computers reach it, or {"error"} to show them.
//               Its address is /cloud/<32 hex digits of its invite's hash>,
//               and every request there is signed as between computers.
// /team, /join  Team bots (./team.ts).
//
// /mail         The bot's email addresses (./mail.ts).
//
// /page/<id>    A page shared from Multibot (./pages.ts).
//
// GET /templates/<id>     A bot its user shared as a copy (./template.ts), for
//               anyone with its link: {"template", "avatar", "starts"}; 404
//               when it is shared no more.
// DELETE /templates/<id>  Authorization: Bearer <secret>: 204, forgotten.
//
// Listening, sharing and deleting answer 429 past 60 a minute from one
// address. A POST is limited only per webhook, as senders such as GitHub,
// Stripe and Slack post for all their customers from shared addresses.
//
// A webhook nothing listened to for 30 days is forgotten too, and registered
// again when its computer next listens.

// What turns a cloud on: the pairing code, an invite, the user's Anthropic
// API key, their time zone, and whether it is their only server.
type Asked = {
  alone: boolean;
  code: string;
  invite: string;
  key: string;
  timeZone: string;
};

const turnOn = async (request: Request, env: Env) => {
  const from = request.headers.get("cf-connecting-ip") ?? "";
  if (!(await env.COMPUTERS.limit({ key: from })).success)
    return json(429, { error: "Too many tries. Wait a minute." });
  const body = await readBody(request, bodyLimit);
  let asked: Partial<Record<keyof Asked, unknown>> = {};
  try {
    asked = Object(JSON.parse(body ?? "")) as typeof asked;
  } catch {
    // Turned down below.
  }
  const { alone, code, invite, key, timeZone } = asked;
  if (
    typeof code !== "string" ||
    code.length !== codeLength ||
    typeof invite !== "string" ||
    typeof key !== "string" ||
    !/^[\x21-\x7e]{1,1024}$/.test(key) ||
    typeof timeZone !== "string"
  )
    return json(400, { error: "Check your invite code and API key." });
  if (!env.CLOUD_KEY || !invitesIn(env.CLOUD_INVITES).includes(invite.trim()))
    return json(403, { error: "That invite code isn't valid." });
  const id = await cloudOf(invite.trim());
  const address = `${new URL(request.url).host}/cloud/${id}`;
  const { error } = await env.CLOUDS.getByName(id).turnOn(
    { address, id },
    { code, key, timeZone },
    alone === true,
  );
  return error ? json(400, { error }) : json(200, { address });
};

// Whether a request shows the secret a webhook's or a page's id is of.
const holds = async (request: Request, id: string) => {
  const secret = bearer(request);
  return Boolean(secret && (await sha256(secret)).slice(0, 32) === id);
};

// Why a request for what `id` names is not its owner's to make, or null: it
// carries the secret the id comes from, and not too often from one address.
const refused = async (request: Request, env: Env, id: string) => {
  if (!(await holds(request, id))) return answer(401);
  const from = request.headers.get("cf-connecting-ip") ?? "";
  return (await env.COMPUTERS.limit({ key: from })).success
    ? null
    : answer(429);
};

const shared = async (request: Request, env: Env, id: string) => {
  const template = env.TEMPLATES.getByName(id);
  if (request.method === "GET") {
    const read = await template.read();
    return read === null
      ? answer(404)
      : new Response(read, {
          headers: {
            "cache-control": "no-store",
            "content-type": "application/json",
          },
        });
  }
  const refusal = await refused(request, env, id);
  if (refusal) return refusal;
  if (request.method !== "DELETE") return answer(400);
  await template.forget();
  return answer(204);
};

export default {
  async fetch(request, env) {
    const { pathname } = new URL(request.url);
    if (pathname === "/cloud" && request.method === "POST")
      return turnOn(request, env);
    if (pathname === "/mail" || pathname.startsWith("/mail/"))
      return mail(request, env);
    const cloud = /^\/cloud\/([0-9a-f]{32})\/openbots(\/|$)/.exec(
      pathname,
    )?.[1];
    if (cloud) {
      if (Number(request.headers.get("content-length") ?? 0) > requestLimit)
        return answer(413);
      return env.CLOUDS.getByName(cloud).fetch(request);
    }
    const [, page, view] =
      /^\/page\/([0-9a-f]{32})(\/view)?$/.exec(pathname) ?? [];
    if (page)
      return answerPage(
        request,
        env,
        page,
        Boolean(view),
        await holds(request, page),
        (limit) => readBody(request, limit),
      );
    if (pathname === "/join" || /^\/team(\/|$)/.test(pathname))
      return teamRequest(request, env);
    const template = /^\/templates\/([0-9a-f]{32})$/.exec(pathname)?.[1];
    if (template) return shared(request, env, template);
    const id = pathname.slice(1);
    if (!/^[0-9a-f]{32}$/.test(id)) return answer(404);
    const hook = env.HOOKS.getByName(id);
    if (request.method === "POST") {
      if (!(await env.POSTS.limit({ key: id })).success) return answer(429);
      const body = await readBody(request, bodyLimit);
      if (body === null) return answer(413);
      const { status, text } = await hook.post([...request.headers], body);
      return answer(status, text);
    }
    // What only the webhook's computer does.
    const refusal = await refused(request, env, id);
    if (refusal) return refusal;
    if (request.method === "DELETE") {
      await hook.forget();
      return answer(204);
    }
    if (
      request.method !== "GET" ||
      request.headers.get("upgrade")?.toLowerCase() !== "websocket" ||
      !isSender(request.headers.get("x-sender")) ||
      (request.headers.get("x-secret")?.length ?? 0) > 1024
    )
      return answer(400);
    return hook.fetch(request);
  },
} satisfies ExportedHandler<Env>;
