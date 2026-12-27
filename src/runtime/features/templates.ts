import type {
  TemplateCard,
  TemplatesCommands,
} from "../../shared/features/templates";
import { defineCard, defineFeature, type FeatureHost } from "../features";
import { relay } from "../relay";
import { hookId } from "../webhook";

// The links to copies of the user's bots they shared while they had several,
// kept at the relay (relay/src/template.ts): each works until the user turns it
// off, or deletes the thread that was its bot. One is named there by the hash of
// a secret only the user's servers hold, so only they take it down.

// What a thread keeps of its link in `templates.sealed`.
type Kept = {
  secret?: string;
  // Whether it is there, as far as the relay said.
  shared?: boolean;
  // The cards that say where it is shared, and one that asked.
  cards?: string[];
  waiting?: string;
};
const keptOf = (host: FeatureHost, threadId: string) =>
  host.thread(threadId).read<Kept>("templates.sealed", {});

// The links to turn off, of threads that are gone, which every server knows of,
// by id: each with its secret until the relay has let go of it. Unsealed, as
// what servers merge is: all it opens is a link about to go.
type Leaving = { [id: string]: { secret: string } | { gone: true } };
const leavingFile = "templates.json";

const timeoutMs = 20_000;
const takeDown = async (secret: string) => {
  const answer = await fetch(`${relay}/templates/${hookId(secret)}`, {
    headers: { authorization: `Bearer ${secret}` },
    method: "DELETE",
    signal: AbortSignal.timeout(timeoutMs),
  }).catch(() => null);
  if (!answer) throw new Error("Multibot's sharing service can't be reached.");
  if (!answer.ok)
    throw new Error(
      answer.status === 429
        ? "That was too often. Wait a minute, then try again."
        : `Multibot's sharing service answered ${answer.status}.`,
    );
};

// The servers here, by the folder the feature keeps its files in, with a link
// the relay has yet to let go of: they look again soon.
const left = new Set<string>();

// Turns off the links let go of, unless the relay can't be reached, which the
// next look tries again.
const clear = async (host: FeatureHost) => {
  const { changed, shared } = host;
  const leaving = await shared.read<Leaving>(leavingFile, {});
  let all = true;
  for (const [id, each] of Object.entries(leaving)) {
    if ("gone" in each) continue;
    const down = await takeDown(each.secret).then(
      () => true,
      () => false,
    );
    if (down)
      await shared.update<Leaving>(leavingFile, {}, (now) => ({
        ...now,
        [id]: { gone: true },
      }));
    else all = false;
  }
  if (all) left.delete(shared.folder);
  else if (!left.has(shared.folder)) {
    left.add(shared.folder);
    // A server that sleeps sets when to wake by what changes.
    changed();
  }
};

export const templates = defineFeature<TemplatesCommands>({
  commands: {
    remove: async (_input, { threadId, host }) => {
      const { cards = [], secret } = await keptOf(host, threadId!);
      if (secret) await takeDown(secret);
      await host.thread(threadId!).write("templates.sealed", {});
      for (const cardId of cards)
        await host.cards
          .change<TemplateCard>(threadId!, cardId, ({ data }) => ({
            data: { ...data, off: true },
          }))
          // The user may have deleted what held it.
          .catch(() => {});
      return null;
    },
    shared: async (_input, { threadId, host }) => {
      const { secret, shared } = await keptOf(host, threadId!);
      if (!secret || !shared) return null;
      // The page on multibots.ca (site/template.ts), or its development site.
      const site = (
        process.env.MULTIBOTS_SITE ?? "https://multibots.ca"
      ).replace(/\/+$/, "");
      return { link: `${site}/bots/${hookId(secret)}` };
    },
  },
  cards: {
    template: defineCard<TemplateCard>({
      text: ({ data: { link, name, off } }) =>
        off
          ? `A copy of ${name} was shared. Its link no longer works.`
          : link
            ? `Shared a copy of ${name}: ${link}`
            : `Didn't share a copy of ${name}.`,
    }),
  },
  // A link that is gone stays gone, and one only the older knows of is taken
  // down too. A thread's own link is as it was last left.
  merge: (file, older, newer) => {
    if (file !== leavingFile) return undefined;
    const both: Leaving = { ...(newer as Leaving) };
    for (const [id, each] of Object.entries(older as Leaving))
      if (!both[id] || "gone" in each) both[id] = each;
    return both;
  },
  name: "templates",
  next: ({ shared }, now) => (left.has(shared.folder) ? now + 15_000 : null),
  onDelete: async ({ threadId, host }) => {
    const { secret } = await keptOf(host, threadId);
    if (!secret) return;
    await host.shared.update<Leaving>(leavingFile, {}, (leaving) => ({
      ...leaving,
      [hookId(secret)]: { secret },
    }));
    // At once, and without whoever deletes it waiting for the relay.
    void clear(host).catch(() => {});
  },
  quiet: ["shared"],
  tick: clear,
});
