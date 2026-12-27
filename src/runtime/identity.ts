import type { Bot } from "@wrkrsh/multibots-runtime";
import { accessoriesSchema, defaultAccessories } from "../avatars/appearance";
import { defaultVoice } from "../shared/voice";

// Who the user's bot is, kept in the folder its threads share: any server
// changes it, and every server has it.

export const identityFile = "identity.json";

export type Identity = Bot & {
  // When its main thread was made, and when it last changed.
  born: number;
  at: number;
  // Whether that was the bot the user had picked as their primary one.
  picked: boolean;
  // What the bots of servers that had yet to meet went by, by their main
  // threads, which are threads like any other since.
  former: { [threadId: string]: Pick<Bot, "instructions" | "name"> };
};

type Main = { createdAt: number; id: string };

export const newIdentity = ({ createdAt, id }: Main): Identity => ({
  accessories: { glasses: "none", hat: "none" },
  at: createdAt,
  born: createdAt,
  former: {},
  hue: 145,
  instructions: "",
  main: id,
  name: "Multibot",
  picked: false,
  voice: defaultVoice,
});

// A thread as it was kept while the user had several bots, each with one.
export type BotBefore = Main & {
  name: string;
  hue: number;
  instructions: string;
} & Partial<Pick<Bot, "accessories" | "voice">>;

// The bot the user has once their several are one: the one they picked as their
// primary bot, else their oldest. Every server makes the same of the same bots.
export const identityOf = (
  bots: BotBefore[],
  primary: string | null,
): Identity => {
  const [bot] = bots.toSorted(
    (a, b) =>
      Number(b.id === primary) - Number(a.id === primary) ||
      a.createdAt - b.createdAt ||
      a.id.localeCompare(b.id),
  ) as [BotBefore];
  return {
    ...newIdentity(bot),
    accessories: accessoriesSchema.parse(
      bot.accessories ?? defaultAccessories(bot.id),
    ),
    hue: bot.hue,
    instructions: bot.instructions,
    name: bot.name,
    picked: bot.id === primary,
    voice: { ...defaultVoice, ...bot.voice },
  };
};

// What two servers' make together: the newer, or of two that had yet to meet,
// the one the user picked, else the one with the older main thread.
export const mergeIdentities = (a: Identity, b: Identity): Identity => {
  const apart = a.main !== b.main;
  const older = a.born < b.born || (a.born === b.born && a.main < b.main);
  const [kept, other] = (
    !apart ? a.at > b.at : a.picked === b.picked ? older : a.picked
  )
    ? [a, b]
    : [b, a];
  const { instructions, main, name } = other;
  return {
    ...kept,
    former: {
      ...other.former,
      ...kept.former,
      ...(apart && { [main]: { instructions, name } }),
    },
  };
};
