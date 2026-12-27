import { routineLimits, type Trigger } from "@wrkrsh/multibots-runtime";
import { z } from "zod";

import { appearanceSchema } from "../../features/avatars/appearance";
import { describeOne } from "../routines";

// A copy of a bot, as its user shared it while Multibots had several: how it
// looked, its instructions, its routines and its skills. The relay
// (relay/src/template.ts) keeps it at a link until its user turns that off; none
// is made any more.

const day = z.number().int().min(0).max(6);
const minuteOfDay = z.number().int().min(0).max(1440);
// When a routine runs, in the time zone of whoever has the copy.
const scheduleSchema = z.discriminatedUnion("kind", [
  z.object({
    days: z.array(day).min(1).max(7),
    hour: z.number().int().min(0).max(23),
    kind: z.literal("weekly"),
    minute: z.number().int().min(0).max(59),
  }),
  z.object({
    days: z.array(day).min(1).max(7),
    from: minuteOfDay,
    kind: z.literal("every"),
    minutes: z.number().int().min(routineLimits.minutes).max(1440),
    until: minuteOfDay,
  }),
]);
const narrowed = {
  only: z.string().optional(),
  where: z
    .array(
      z.object({
        field: z.string(),
        is: z.enum(["is", "isNot", "contains", "lacks"]),
        values: z.array(z.string()),
      }),
    )
    .optional(),
};
// What starts a routine: `words` say what a feature had it wait for.
const triggerSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("schedule"), schedule: scheduleSchema }),
  z.object({ kind: z.literal("webhook"), ...narrowed }),
  z.object({
    kind: z.literal("event"),
    on: z.string(),
    spec: z.unknown(),
    words: z.string(),
    ...narrowed,
  }),
]);

export const templateSchema = z.object({
  appearance: appearanceSchema,
  instructions: z.string(),
  name: z.string().trim().min(1).max(200),
  routines: z
    .array(
      z.object({
        instructions: z.string(),
        title: z.string().min(1).max(200),
        triggers: z.array(triggerSchema).min(1).max(routineLimits.triggers),
      }),
    )
    .max(routineLimits.routines),
  skills: z
    .array(
      z.object({
        content: z.string(),
        description: z.string(),
        name: z.string().min(1).max(200),
      }),
    )
    .max(200),
});
export type Template = z.infer<typeof templateSchema>;

const triggerIn = (
  trigger: Template["routines"][number]["triggers"][number],
  timeZone: string,
): Trigger =>
  trigger.kind === "schedule"
    ? { ...trigger, schedule: { ...trigger.schedule, timeZone } }
    : trigger;

// What starts a template's routine, a line each, with what narrows it.
export const startsOf = (
  { triggers }: Template["routines"][number],
  timeZone: string,
) =>
  triggers.flatMap((trigger) => {
    const { narrowed, text } = describeOne(
      triggerIn(trigger, timeZone),
      null,
      undefined,
    );
    return [text, ...narrowed];
  });

// What a card about a copy the user shared holds: where it is, and whether it
// no longer is.
export type TemplateCard = { name: string; link?: string; off?: boolean };

export type TemplatesCommands = {
  // About a thread: the link to a copy of the bot it was, while it is shared.
  shared: { input: null; result: { link: string } | null };
  // Turns that link off.
  remove: { input: null; result: null };
};
