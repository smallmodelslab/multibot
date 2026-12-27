import { tool, type ToolSet } from "ai";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { z } from "zod";

import type { Skill, SkillsCommands } from "../../shared/features/skills";
import { defineFeature, type FeatureHost } from "../features";

// Skills: how to do a task, saved by the bot from chat, or brought over from
// Grok Bot. Each is a Markdown file in the folder the threads share, its name,
// its description and whether it is off ahead of what it says. A thread is told
// those of each that is on as a run begins, and reads the rest when it uses one.

const file = /^---\r?\n([\s\S]*?)\r?\n---\r?\n\s*([\s\S]*)$/;

// A value ahead of a skill, quoted or, in a file written by hand, not.
const valueOf = (written: string) => {
  try {
    return String(JSON.parse(written));
  } catch {
    return written;
  }
};

const parse = (id: string, text: string) => {
  const [, head = "", says = text] = file.exec(text) ?? [];
  const values = new Map(
    head.split(/\r?\n/).map((line) => {
      const colon = line.indexOf(":");
      return [
        line.slice(0, colon).trim(),
        valueOf(line.slice(colon + 1).trim()),
      ];
    }),
  );
  const skill: Skill = {
    description: values.get("description") ?? "",
    id,
    name: values.get("name") || id,
    on: values.get("on") !== "false",
  };
  return { says, skill };
};

const written = ({ description, name, on }: Omit<Skill, "id">, says: string) =>
  `---\nname: ${JSON.stringify(name)}\ndescription: ${JSON.stringify(description)}\n${on ? "" : "on: false\n"}---\n\n${says.trim()}\n`;

const pathOf = (host: FeatureHost, id: string) =>
  join(host.shared.folder, `${id}.md`);

// The skills as last read from each server's folder, with the files they were
// read from, so a run reads only those that changed.
type Read = { mtimeMs: number; size: number; skill: Skill };
const lastRead = new Map<string, Map<string, Read>>();

const absent = (error: NodeJS.ErrnoException) => {
  if (error.code !== "ENOENT") throw error;
  return null;
};

const library = async (host: FeatureHost): Promise<Skill[]> => {
  const { disk, shared } = host;
  const before = lastRead.get(shared.folder);
  const now = new Map<string, Read>();
  const entries = await disk.entries(shared.folder).catch(absent);
  await Promise.all(
    (entries ?? []).map(async (entry) => {
      if (!entry.isFile() || !entry.name.endsWith(".md")) return;
      const id = entry.name.slice(0, -".md".length);
      const path = pathOf(host, id);
      // One deleted meanwhile is left out.
      const info = await disk.lstat(path).catch(absent);
      if (!info) return;
      const { mtimeMs, size } = info;
      const read = before?.get(id);
      if (read?.mtimeMs === mtimeMs && read.size === size) {
        now.set(id, read);
        return;
      }
      const text = await disk.readFile(path).catch(absent);
      if (text)
        now.set(id, { mtimeMs, size, skill: parse(id, text.toString()).skill });
    }),
  );
  lastRead.set(shared.folder, now);
  return [...now.values()]
    .map(({ skill }) => skill)
    .sort((a, b) => a.name.localeCompare(b.name));
};

const says = async (host: FeatureHost, { id }: Skill) =>
  parse(id, (await host.disk.readFile(pathOf(host, id))).toString()).says;

// A name as the user may say it, whatever its case and spaces.
const plain = (name: string) =>
  name.normalize("NFKC").toLowerCase().replace(/\s+/g, " ").trim();

// The skill the bot means by a name in a thread: one that is on, first one named
// for the bot that thread was, whose own had another's name, then as it is named;
// else one that is off.
const meant = (skills: Skill[], name: string, thread: string | null) => {
  const has = skills.filter(({ on }) => on);
  const named = (skill: Skill) => plain(skill.name) === plain(name);
  const its = plain(`${name} (${thread})`);
  return (
    has.find((skill) => plain(skill.name) === its) ??
    has.find(named) ??
    has.find((skill) => plain(skill.name).startsWith(`${plain(name)} (`)) ??
    skills.find(named)
  );
};

const off = ({ name }: Skill) =>
  `“${name}” is off. The user turns it on under Skills in Settings.`;

const oneLine = (text: string) => text.replace(/\s+/g, " ").trim();

// One skill is saved at a time, so the next of its name finds it.
let saving: Promise<unknown> = Promise.resolve();
const inTurn = <T>(save: () => Promise<T>) => {
  const saved = saving.then(save);
  saving = saved.catch(() => {});
  return saved;
};

// Saves a skill, over one given its id, or as a new one, in a file named for
// it that no skill had before.
const save = async (
  host: FeatureHost,
  { id: kept, ...skill }: Omit<Skill, "id"> & { id?: string },
  text: string,
): Promise<Skill> => {
  const slug = [...plain(skill.name).replace(/[^\p{L}\p{M}\p{N}]+/gu, "-")]
    .slice(0, 50)
    .join("")
    .replace(/^-|-$/g, "");
  const id = kept ?? `${slug || "skill"}-${randomUUID().slice(0, 8)}`;
  const { disk, shared } = host;
  await disk.mkdir(shared.folder, { recursive: true });
  const ready = join(shared.folder, `.${randomUUID()}.tmp`);
  try {
    await disk.writeFile(ready, written(skill, text));
    await disk.rename(ready, pathOf(host, id));
  } finally {
    await disk.rm(ready, { force: true });
  }
  return { ...skill, id };
};

// Turns skills on or off.
const turn = async (host: FeatureHost, ids: string[], on: boolean) => {
  const all = await library(host);
  for (const skill of all)
    if (ids.includes(skill.id) && skill.on !== on)
      await save(host, { ...skill, on }, await says(host, skill));
  await host.shared.scan();
};

// While the user had several bots, each had skills turned on or off for it
// alone: one any of them had is on. Once for what each had, by its thread, as
// the user may turn it off since, but another server may have had it otherwise.
type Choices = { [skillId: string]: boolean };
const gather = async (host: FeatureHost) => {
  const threads = await Promise.all(
    host.threads
      .list()
      .map(
        async ({ id }) =>
          [id, await host.thread(id).read<Choices>("skills.json", {})] as const,
      ),
  );
  const gathered = await host.shared.read<{ [threadId: string]: Choices }>(
    "skills.json",
    {},
  );
  const fresh = new Set(
    threads.flatMap(([id, choices]) =>
      JSON.stringify(choices) === JSON.stringify(gathered[id] ?? {})
        ? []
        : Object.keys(choices),
    ),
  );
  if (!fresh.size) return;
  const all = (await library(host)).filter(({ id }) => fresh.has(id));
  const had = ({ id, on }: Skill) =>
    threads.some(([, choices]) => choices[id] ?? on);
  for (const on of [true, false])
    await turn(
      host,
      all.filter((skill) => had(skill) === on).map(({ id }) => id),
      on,
    );
  await host.shared.write("skills.json", Object.fromEntries(threads));
};

export const skills = defineFeature<SkillsCommands>({
  commands: {
    delete: async ({ id }, { host }) => {
      const skill = (await library(host)).find((each) => each.id === id);
      if (skill) {
        await host.disk.rm(pathOf(host, id), { force: true });
        await host.shared.scan();
      }
      return null;
    },
    library: (_input, { host }) => library(host),
    read: async ({ id }, { host }) => {
      const skill = (await library(host)).find((each) => each.id === id);
      return skill ? says(host, skill) : null;
    },
    turn: async ({ id, on }, { host }) => {
      await inTurn(() => turn(host, [id], on));
      return null;
    },
  },
  // Each of the bot's skills, on: one the library has already as it is, or else
  // as a new one, named for the bot when another has its name.
  onImport: async ({ profile, skills: brought }, { host }) => {
    if (!brought.length) return;
    await inTurn(async () => {
      const kept = await library(host);
      for (const { content, description, name } of brought) {
        const text = content.trim() || description;
        const base = oneLine(name);
        let as = base;
        let skill: Skill | undefined;
        for (let n = 1; !skill; n += 1) {
          const there = kept.filter((each) => plain(each.name) === plain(as));
          for (const each of there)
            if ((await says(host, each)).trim() === text) skill = each;
          if (skill) await turn(host, [skill.id], true);
          else if (!there.length) {
            skill = await save(
              host,
              { description: oneLine(description), name: as, on: true },
              text,
            );
            kept.push(skill);
          }
          as = `${base} (${oneLine(profile.name)}${n > 1 ? ` ${n}` : ""})`;
        }
      }
    });
    await host.shared.scan();
  },
  harmless: { read_skill: true },
  name: "skills",
  quiet: ["library", "read"],
  prompt: async ({ host }) => {
    const has = (await library(host)).filter(({ on }) => on);
    return has.length
      ? `Your skills, each how to do a task. Before you do what one is for, or when the user asks for one by name, read it with read_skill and follow it:\n${has.map(({ description, name }) => `- ${name}${description ? `: ${description.slice(0, 300)}` : ""}`).join("\n")}`
      : "";
  },
  looksWith: ["read_skill"],
  start: (host) => {
    void inTurn(() => gather(host)).catch(() => {});
    return () => {};
  },
  tools: async ({ host, thread, working }): Promise<ToolSet> => {
    const save_skill = tool({
      description:
        "Saves how to do a task as a skill, when the user asks you to: you can then do it again the same way in any thread.",
      execute: async ({ description, instructions, name, replace }) => {
        const skill = await inTurn(async () => {
          const there = meant(await library(host), name, thread.title);
          if (there && !there.on)
            throw new Error(
              `There is a skill of that name already. ${off(there)} Until then, pick another name.`,
            );
          if (there && !replace)
            throw new Error(
              `There is a skill called “${there.name}” already. To change it, read it, then save it whole with replace; else pick another name.`,
            );
          return save(
            host,
            {
              description: oneLine(description),
              id: there?.id,
              name: there?.name ?? oneLine(name),
              on: there?.on ?? true,
            },
            instructions,
          );
        });
        await host.shared.scan();
        return `Saved “${skill.name}”. The user reads it, turns it on and off and deletes it under Skills in Settings.`;
      },
      inputSchema: z.object({
        description: z
          .string()
          .min(1)
          .describe(
            "One line on what it does and when to use it: all you see of it before reading it",
          ),
        instructions: z
          .string()
          .min(1)
          .describe(
            "All you need in a thread that has none of this conversation, in Markdown: when to use it, the inputs and access it needs, the steps in order with the rules for deciding, how to check the result, what to return, and what needs the user's approval. Never a password or key.",
          ),
        name: z.string().min(1).describe("What the user calls it"),
        replace: z
          .boolean()
          .optional()
          .describe("Saves over the skill of that name"),
      }),
    });
    if (!(await library(host)).length) return { save_skill };
    return {
      read_skill: tool({
        description:
          "Reads one of your skills, to follow it. One the user asks for that you aren't told of may be off, which this says.",
        execute: async ({ name }) => {
          const all = await library(host);
          const skill = meant(all, name, thread.title);
          if (!skill?.on) {
            const has = all
              .filter(({ on }) => on)
              .map((each) => `“${each.name}”`);
            throw new Error(
              `${
                skill ? off(skill) : `There is no skill called “${name}”.`
              } You have ${has.join(", ") || "none"}.`,
            );
          }
          working(`Using ${skill.name}`);
          return says(host, skill);
        },
        inputSchema: z.object({ name: z.string() }),
      }),
      save_skill,
    };
  },
});
