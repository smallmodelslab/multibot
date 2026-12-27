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
  // When the user picked that as their primary bot, or 0.
  picked: number;
  // What the user's other bots went by, by the threads that are theirs since,
  // each with when it changed.
  former: {
    [threadId: string]: Pick<Bot, "instructions" | "name"> & { at: number };
  };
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
  picked: 0,
  voice: defaultVoice,
});

// A thread as it was kept while the user had several bots, each with one, and
// when that last changed.
export type BotBefore = Main & {
  at: number;
  name: string;
  hue: number;
  instructions: string;
} & Partial<Pick<Bot, "accessories" | "voice">>;

// The bot the user has once their several are one: the one they picked as their
// primary bot, else their oldest. Every server makes the same of the same bots.
export const identityOf = (
  bots: BotBefore[],
  primary: { botId: string | null; at: number },
): Identity => {
  const [bot, ...others] = bots.toSorted(
    (a, b) =>
      Number(b.id === primary.botId) - Number(a.id === primary.botId) ||
      a.createdAt - b.createdAt ||
      a.id.localeCompare(b.id),
  ) as [BotBefore, ...BotBefore[]];
  return {
    ...newIdentity(bot),
    accessories: accessoriesSchema.parse(
      bot.accessories ?? defaultAccessories(bot.id),
    ),
    at: bot.at,
    former: Object.fromEntries(
      others.map(({ at, id, instructions, name }) => [
        id,
        { at, instructions, name },
      ]),
    ),
    hue: bot.hue,
    instructions: bot.instructions,
    name: bot.name,
    picked: bot.id === primary.botId ? primary.at : 0,
    voice: { ...defaultVoice, ...bot.voice },
  };
};

// What two servers' make together: the newer, or of two that had yet to meet,
// the one the user picked last, else the one with the older main thread.
export const mergeIdentities = (a: Identity, b: Identity): Identity => {
  const apart = a.main !== b.main;
  const older = a.born < b.born || (a.born === b.born && a.main < b.main);
  const [kept, other] = (
    !apart ? a.at > b.at : a.picked === b.picked ? older : a.picked > b.picked
  )
    ? [a, b]
    : [b, a];
  const { at, instructions, main, name } = other;
  const former = { ...kept.former };
  for (const [id, entry] of Object.entries({
    ...other.former,
    ...(apart && { [main]: { at, instructions, name } }),
  }))
    if (!(former[id] && former[id].at >= entry.at)) former[id] = entry;
  return { ...kept, former };
};
