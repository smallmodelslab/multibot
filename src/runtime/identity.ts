import type { Bot, BotChange } from "@wrkrsh/multibots-runtime";
import { accessoriesSchema, defaultAccessories } from "../avatars/appearance";
import { defaultVoice } from "../shared/voice";

// Who the user's bot is, kept in the folder its threads share: any server
// changes it, and every server has it.

export const identityFile = "identity.json";

// A pin or a change of computer on an older release dates the whole bot.json
// anew. Keep edits made since the upgrade apart from those snapshots.
type Profile = Omit<Bot, "main">;
type Edits = {
  [K in keyof Profile]?: { at: number; value: Profile[K] };
};
type Former = Pick<Bot, "instructions" | "name"> & {
  at: number;
  edits?: Pick<Edits, "name" | "instructions">;
};

export type Identity = Bot & {
  // When its main thread was made, and when its old profile was last saved.
  born: number;
  at: number;
  edits?: Edits;
  // When the user picked that as their primary bot, or 0.
  picked: number;
  // What the user's other bots went by, by the threads that are theirs since,
  // each with when it changed.
  former: { [threadId: string]: Former };
};

export const editProfile = (edits: Edits = {}, change: BotChange): Edits => {
  const next = { ...edits };
  for (const key of Object.keys(change) as (keyof Profile)[]) {
    const value = change[key];
    if (value === undefined) continue;
    const at = Math.max(Date.now(), (edits[key]?.at ?? 0) + 1);
    Object.assign(next, { [key]: { at, value } });
  }
  return next;
};

const mergedEdits = (a: Edits = {}, b: Edits = {}) => {
  const edits = { ...b };
  for (const key of Object.keys(a) as (keyof Profile)[]) {
    const edit = a[key]!;
    if (!b[key] || edit.at > b[key].at) Object.assign(edits, { [key]: edit });
  }
  return edits;
};

export const profileOf = (base: Identity): Profile => {
  const { edits } = base;
  return {
    accessories: edits?.accessories?.value ?? base.accessories,
    hue: edits?.hue?.value ?? base.hue,
    instructions: edits?.instructions?.value ?? base.instructions,
    name: edits?.name?.value ?? base.name,
    voice: edits?.voice?.value ?? base.voice,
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
  // An independently edited bot becomes a thread with its own name and
  // instructions. Only edits to the same main thread change the kept bot.
  const { at, instructions, main, name } = other;
  const edits = {
    ...(other.edits?.name && { name: other.edits.name }),
    ...(other.edits?.instructions && {
      instructions: other.edits.instructions,
    }),
  };
  const former = { ...kept.former };
  for (const [id, entry] of Object.entries<Former>({
    ...other.former,
    ...(apart && { [main]: { at, instructions, name, edits } }),
  })) {
    if (id === kept.main) continue;
    const before = former[id];
    former[id] = before
      ? {
          ...(before.at >= entry.at ? before : entry),
          edits: mergedEdits(entry.edits, before.edits),
        }
      : entry;
  }
  return {
    ...kept,
    edits: apart ? kept.edits : mergedEdits(a.edits, b.edits),
    former,
    picked: apart ? kept.picked : Math.max(a.picked, b.picked),
  };
};
