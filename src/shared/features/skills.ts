// The bot's skills: how to do a task, saved to be read again when it is next
// done, in any of its threads.
export type Skill = {
  id: string;
  name: string;
  // One line on what it is for.
  description: string;
  // Whether the user has the bot use it.
  on: boolean;
};

export type SkillsCommands = {
  // Every skill, by name.
  library: { input: null; result: Skill[] };
  // What a skill says, as Markdown; null for one deleted.
  read: { input: { id: string }; result: string | null };
  delete: { input: { id: string }; result: null };
  turn: { input: { id: string; on: boolean }; result: null };
};
