import {
  cardsWaiting,
  draftsWaiting,
  type Thread,
} from "@wrkrsh/multibots-runtime";

// What of a thread's is for the user to look at: what it asks of them, and what
// it said that they haven't seen.

// What a thread says it is doing while it uses its server's screen, as the user
// would.
export const usingScreen = "Using the screen";
// And between its tools: the typing dots say that with no words beside them.
export const thinking = "Thinking";

// What of a thread's waits for the user: the drafts to send or not, and the
// cards to decide.
export const waits = (thread: Pick<Thread, "drafts" | "waiting">) => [
  ...(thread.drafts ? [draftsWaiting(thread.drafts)] : []),
  ...(thread.waiting ? [cardsWaiting(thread.waiting)] : []),
];

// How far the user has seen a thread's conversation, by its id: to the message
// that was its newest at `at`, or none when they marked it unread then.
export type Seen = { id: string | null; at: number };
export type SeenBots = { [threadId: string]: Seen };

// When a change to what was kept at `before` is made: later than it, though
// another computer's clock is ahead of this one's.
export const after = (before: number | undefined) =>
  Math.max(Date.now(), (before ?? 0) + 1);

// Whether one says more than another: the one that came later.
export const laterSeen = (a: Seen, b: Seen | undefined) => !b || a.at > b.at;

// Whether a thread said something the user hasn't seen, or another of their
// threads did to it, or they marked it unread and haven't written to it since.
// What shows what the user did themselves (`known`) is no news to them.
export const unread = (
  { last }: Pick<Thread, "last">,
  seen: Seen | undefined,
) => {
  const theirs = last?.role === "user" && !last.from;
  return seen?.id === null
    ? !(theirs && last.at > seen.at)
    : Boolean(last) && !theirs && !last!.known && seen?.id !== last!.id;
};
