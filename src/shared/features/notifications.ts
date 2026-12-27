import { laterSeen, type SeenBots } from "../attention";

// Notifications: whether a thread's are on, and how far the user has seen each
// thread, kept for all their computers, so each shows the same and none tells
// them what they saw on another.

// What is kept of a thread: its switch, once it was turned, and when; and how
// far its conversation was seen.
type Kept = { on?: boolean; at?: number; seen?: SeenBots[string] };
export type NotificationsKept = { [threadId: string]: Kept };

// A thread's are on until it is turned off.
export const notifies = (kept: NotificationsKept, threadId: string) =>
  kept[threadId]?.on !== false;

// How far each thread was seen, as it is kept, and back.
export const keptSeen = (seen: SeenBots): NotificationsKept =>
  Object.fromEntries(
    Object.entries(seen).map(([threadId, each]) => [threadId, { seen: each }]),
  );
export const seenOf = (kept: NotificationsKept): SeenBots =>
  Object.fromEntries(
    Object.entries(kept).flatMap(([threadId, { seen }]) =>
      seen ? [[threadId, seen]] : [],
    ),
  );

// What is kept with what is later of the other; itself when none is.
export const withLater = (
  kept: NotificationsKept,
  other: NotificationsKept,
): NotificationsKept => {
  let made = kept;
  for (const [threadId, theirs] of Object.entries(other)) {
    const ours = kept[threadId];
    const turned = theirs.at !== undefined && theirs.at > (ours?.at ?? -1);
    const saw = theirs.seen && laterSeen(theirs.seen, ours?.seen);
    if (turned || saw)
      made = {
        ...made,
        [threadId]: {
          ...ours,
          ...(turned && { at: theirs.at, on: theirs.on }),
          ...(saw && { seen: theirs.seen }),
        },
      };
  }
  return made;
};

// All are about every thread, answered by any server at once, not in the turn
// of the thread they name.
export type NotificationsCommands = {
  get: { input: null; result: NotificationsKept };
  turn: { input: { threadId: string; on: boolean }; result: null };
  see: { input: SeenBots; result: null };
};

// What the window asks of the app itself (src/main/features).
export type NotificationsApp = {
  // The thread that is on screen, by id.
  shows: (threadId: string | null) => void;
  // What the window saw of the threads, told to the user's servers once they
  // are at this computer: a window left open sees what nobody does.
  saw: (seen: SeenBots) => void;
};
