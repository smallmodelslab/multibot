import { tool } from "ai";
import { z } from "zod";

import {
  keptSeen,
  withLater,
  type NotificationsCommands,
  type NotificationsKept,
} from "../../shared/features/notifications";
import { after } from "../../shared/attention";
import { defineFeature, type FeatureHost } from "../features";

// Whether the user is told when a thread answers or waits for them, and how far
// they have seen each thread, kept in the folder the threads share. The app on
// the computer they are at tells them (src/main/features/notifications.ts).

const file = "notifications.json";
const keep = async ({ shared }: FeatureHost, change: NotificationsKept) => {
  const kept = await shared.read<NotificationsKept>(file, {});
  if (withLater(kept, change) !== kept)
    await shared.update<NotificationsKept>(file, {}, (now) =>
      withLater(now, change),
    );
  return null;
};
const turn = async ({ shared }: FeatureHost, threadId: string, on: boolean) => {
  await shared.update<NotificationsKept>(file, {}, (kept) =>
    withLater(kept, { [threadId]: { at: after(kept[threadId]?.at), on } }),
  );
  return null;
};

export const notifications = defineFeature<NotificationsCommands>({
  commands: {
    get: (_input, { host }) => host.shared.read(file, {}),
    see: (seen, { host }) => keep(host, keptSeen(seen)),
    turn: ({ threadId, on }, { host }) => turn(host, threadId, on),
  },
  merge: (_file, older, newer) => {
    const kept = newer as NotificationsKept;
    const both = withLater(kept, older as NotificationsKept);
    return both === kept ? undefined : both;
  },
  name: "notifications",
  quiet: ["get", "see"],
  tools: ({ threadId, host }) => ({
    set_notifications: tool({
      description:
        "Turns on or off the notifications the user's computers show when you answer or wait for them in this thread. Only when they ask you to. They are on until turned off.",
      execute: async ({ on }) => {
        await turn(host, threadId, on);
        return `This thread's notifications are ${on ? "on" : "off"}.`;
      },
      inputSchema: z.object({ on: z.boolean() }),
    }),
  }),
});
