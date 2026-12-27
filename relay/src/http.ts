import { createHash, timingSafeEqual } from "node:crypto";

import { proofOf, signRequest, skewMs } from "../../src/shared/peer";
import type { Env } from "./env";

// What the relay reads of requests and answers.

const bodyLimit = 64 * 1024;

export const json = (status: number, body: unknown, proof?: string) =>
  Response.json(body, {
    headers: proof ? { "x-openbots-proof": proof } : {},
    status,
  });

export const answer = (status: number, text?: string) =>
  new Response(text ?? null, {
    headers: text === undefined ? {} : { "content-type": "text/plain" },
    status,
  });

export const sha256 = (text: string) =>
  createHash("sha256").update(text).digest("hex");

// A list of invites in a secret, and the id of the cloud an invite turns on,
// which stands for its user.
export const invitesIn = (list = "") => list.split(/[\s,]+/).filter(Boolean);
export const cloudOf = (invite: string) =>
  sha256(`cloud ${invite}`).slice(0, 32);

// The secret a computer proves itself with.
export const bearer = (request: Request) =>
  /^Bearer\s+(\S+)$/i.exec(request.headers.get("authorization") ?? "")?.[1];

// Whether a request shows the secret a webhook's or a page's id is of.
const holds = (request: Request, id: string) => {
  const secret = bearer(request);
  return Boolean(secret && sha256(secret).slice(0, 32) === id);
};

// Why a request for what `id` names is not its owner's to make, or null: it
// carries the secret the id comes from, and not too often from one address.
export const refused = async (request: Request, env: Env, id: string) => {
  if (!holds(request, id)) return answer(401);
  const from = request.headers.get("cf-connecting-ip") ?? "";
  return (await env.COMPUTERS.limit({ key: from })).success
    ? null
    : answer(429);
};

export const messageOf = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

// The body as text, or null once it passes the limit, read no further.
export const readBody = async (request: Request, largest = bodyLimit) => {
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let size = 0;
  for await (const chunk of (request.body ??
    new ReadableStream()) as ReadableStream<Uint8Array<ArrayBuffer>>) {
    size += chunk.byteLength;
    if (size > largest) return null;
    chunks.push(chunk);
  }
  return new Blob(chunks).text();
};

// Whether a request was signed just now by someone who holds `code`
// (src/shared/peer.ts), sent to `address`: its signature, or null.
export const verify = (
  code: string,
  address: string,
  request: {
    method: string;
    path: string;
    at: string;
    body: string;
    signature: string;
  },
) => {
  const given = Buffer.from(request.signature);
  const signature = signRequest(code, { ...request, address });
  return Math.abs(Date.now() - Number(request.at)) <= skewMs &&
    given.length === signature.length &&
    timingSafeEqual(given, Buffer.from(signature))
    ? signature
    : null;
};

// A request someone who holds `code` signed, sent to `address`: its body, and
// what proves the answer comes from one who holds it too. Null for any other,
// and for one whose body passes `largest`.
export const signed = async (
  request: Request,
  code: string,
  address: string,
  path: string,
  largest?: number,
) => {
  const body =
    request.method === "POST" ? await readBody(request, largest) : "";
  if (body === null) return null;
  const signature = verify(code, address, {
    at: request.headers.get("x-openbots-at") ?? "",
    body,
    method: request.method,
    path,
    signature: request.headers.get("x-openbots-signature") ?? "",
  });
  return signature ? { body, proof: proofOf(code, signature) } : null;
};
