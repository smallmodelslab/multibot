import type { Sender } from "@wrkrsh/webhooks";
import type { BoardElement, BoardFile } from "@wrkrsh/whiteboard/scene";

// What a Multibot GUI and the Multibot runtime say to each other: the
// runtime keeps the user's bot and runs its threads, finds the user's other
// computers and routes commands to them; a GUI, such as Multibot's window or
// Multiwork's, shows them. They talk over a private local socket
// (./connect.ts).

// The protocol this package speaks: a runtime answers GUIs and other computers
// of its own alone. A GUI of a newer one has the runtime update, and one of an
// older one is too old. A feature doesn't raise it: runtimes and GUIs say what
// they can do by name (`can`).
export const protocol = 8;

// Whether a computer's runtime can do something beyond its protocol, by name,
// as a feature's: one of a release before it can't.
export const can = (host: Pick<Host, "can"> | undefined, name: string) =>
  Boolean(host?.can?.includes(name));

// The folder all the threads share, which every server keeps as it keeps a
// thread's, by its id among them. It is no thread: no server lists it.
export const sharedId = "shared";

// When a routine wakes its bot: a time, once or every week on chosen days,
// or every so many minutes within hours of chosen days; or whenever its
// webhook is called. Days are 0 for Sunday to 6 for Saturday; times are
// wall-clock in `timeZone`, minutes after midnight (`until` up to 1440, the
// day's end), so a routine keeps its time across daylight saving changes.
export type Schedule =
  | { kind: "once"; at: number }
  | {
      kind: "weekly";
      days: number[];
      hour: number;
      minute: number;
      timeZone: string;
    }
  | {
      kind: "every";
      minutes: number;
      days: number[];
      from: number;
      until: number;
      timeZone: string;
    }
  | { kind: "webhook" };

// One of the things that start a routine: a time; a call of its webhook; or
// something that happens, of a kind a feature declares (`on`), such as mail
// that comes in, with what it waits for in words and, for that feature alone,
// as it keeps it. One of the last two may be narrowed: to what meets every
// condition of `where` on its fields, and then to what fits a description
// (`only`), which a model checks before a run starts.
export type Trigger =
  | { kind: "schedule"; schedule: Exclude<Schedule, { kind: "webhook" }> }
  | ({ kind: "webhook" } & Narrowed)
  | ({ kind: "event"; on: string; words: string; spec: unknown } & Narrowed);
export type Narrowed = { where?: Condition[]; only?: string };
// A field, by its path ("body.action"), that is one of some values, or holds
// one of them, whatever their case; or that does neither.
export type Condition = {
  field: string;
  is: "is" | "isNot" | "contains" | "lacks";
  values: string[];
};

// A run of a routine: what started it, which may be the user, to test it or
// with a button elsewhere, as on a page; and once it ended, when, and why it
// failed if it did. It runs until then.
export type RoutineRun = {
  id: string;
  at: number;
  by: "schedule" | "webhook" | "event" | "test" | "user";
  endedAt?: number;
  error?: string;
};

// What routines are held to, so a busy trigger can't run away with the user's
// model: how many a bot has, and the triggers of each; the runs kept of each;
// the minutes between scheduled runs; and the runs started within an hour, of
// one and of them all.
export const routineLimits = {
  hourly: { all: 300, one: 200 },
  minutes: 5,
  routines: 50,
  runs: 20,
  triggers: 8,
};

// How a bot sounds in a voice chat. On ChatGPT the voices are those of
// Codex's voice mode (gpt-live-1-codex); its calls take nothing but the
// voice, so the pace and the language are asked of the voice in words.
// Asked to, it speaks slower, but no faster than it does. On the user's own
// speech model the voice is one its server offers.
export type VoiceSettings = {
  voice: string;
  // Null for the speech server's default.
  ownVoice: string | null;
  speed: "normal" | "slow";
  // Null to speak whatever the user speaks.
  language: string | null;
};

// What the bot wears on its avatar.
export type Accessories = {
  hat: "none" | "beanie" | "cap" | "top-hat" | "party";
  glasses: "none" | "round" | "square" | "sunglasses";
};

// A bot of Grok Bot's, in the recipe Grok Bot shares its templates in: its
// profile (`description` is its instructions), what it remembers, its
// skills, routines and plugins, and the skill it starts with. A bot read
// from Grok Bot's app on this computer has its profile alone.
type GrokPiece = { name: string; description: string; content: string };
export type GrokRecipe = {
  profile: { name: string; description: string; avatarColor?: string };
  memory: {
    kind?: string | null;
    createdAt?: string | null;
    content: string;
  }[];
  skills: GrokPiece[];
  routines: GrokPiece[];
  plugins: { name: string }[];
  gettingStarted?: { skill: string };
};

// Whether a host's threads can see and use its screen, through the Multidesktop
// Multibot carries: they can, or the system has yet to allow it, or the host
// has no screen for them.
export type Screen = "ready" | "blocked" | null;

// A Multibot client: this computer, another of the user's on their tailnet,
// or Multibot Cloud, a server of theirs that Multibot hosts. A server keeps
// a copy of every thread and runs them; a computer with server mode off only
// shows them, as the phone does.
export type Host = {
  id: string;
  name: string;
  os: string;
  self: boolean;
  online: boolean;
  // Whether it is a server. Those of protocols before 8 say so as `server`, and
  // count none that doesn't as one: they can't share threads with this one.
  serves: boolean;
  // How many threads it holds now, running or in a voice chat: a thread's
  // next run goes to the server holding the fewest.
  running: number;
  // What its threads run on first: ChatGPT, Grok, or the id of a model the
  // user hosts; null while it has none, and its threads cannot answer.
  model: string | null;
  // What its voice chats run on: ChatGPT's voice mode, or the user's own
  // transcription and speech models with the voices the first speech
  // server offers; null while it has neither.
  voice: { kind: "chatgpt" } | { kind: "own"; voices: string[] } | null;
  screen: Screen;
  // The protocol its runtime speaks: one of another is no server to this one,
  // and is shown to be updated.
  protocol: number;
  // It is Multibot Cloud.
  cloud?: boolean;
  // What its runtime can do beyond its protocol, by name (`can`).
  can?: string[];
};

// The server a thread runs on when the user picked one, by its host's id and its
// name, shown while it is offline.
export type RunsOn = { id: string; name: string };

// What a thread is doing, as the server writing it says: what it works on
// while it runs, and the voice chat it is in, by its call's id.
export type ThreadStatus = {
  working: string | null;
  call: string | null;
  // The latest words above the whiteboard's composer, never a chat reply.
  boardText?: string;
};

export type Typeset = { png: string; width: number; height: number };

// A file sent with a message, kept in the thread's folder.
export type Attachment = {
  name: string;
  // In the thread's folder.
  path: string;
  size: number;
  type: string;
  // An image's or a video's, in pixels, when known.
  width?: number;
  height?: number;
};

// What a file is, by its name's extension, for one nothing else says.
const fileTypes: { [extension: string]: string } = {
  aac: "audio/aac",
  avif: "image/avif",
  bmp: "image/bmp",
  css: "text/css",
  csv: "text/csv",
  doc: "application/msword",
  docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  eml: "message/rfc822",
  flac: "audio/flac",
  gif: "image/gif",
  htm: "text/html",
  html: "text/html",
  ico: "image/x-icon",
  ipynb: "application/x-ipynb+json",
  jpeg: "image/jpeg",
  jpg: "image/jpeg",
  js: "text/javascript",
  json: "application/json",
  m4a: "audio/mp4",
  m4v: "video/mp4",
  md: "text/markdown",
  mjs: "text/javascript",
  mov: "video/quicktime",
  mp3: "audio/mpeg",
  mp4: "video/mp4",
  oga: "audio/ogg",
  ogg: "audio/ogg",
  opus: "audio/ogg",
  pdf: "application/pdf",
  png: "image/png",
  ppt: "application/vnd.ms-powerpoint",
  pptx: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  svg: "image/svg+xml",
  tsv: "text/tab-separated-values",
  txt: "text/plain",
  wav: "audio/wav",
  webm: "video/webm",
  webp: "image/webp",
  xhtml: "text/html",
  xls: "application/vnd.ms-excel",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  yaml: "application/yaml",
  yml: "application/yaml",
  zip: "application/zip",
};
export const fileType = (name: string) =>
  fileTypes[name.slice(name.lastIndexOf(".") + 1).toLowerCase()] ??
  "application/octet-stream";

export type Message = {
  id: string;
  role: "user" | "bot" | "error";
  text: string;
  at: number;
  // A whiteboard prompt or its error. Prompt edits go back to the board.
  board?: true;
  // The precise board point under a dropped prompt, independent of the viewport.
  boardAt?: [number, number];
  attachments?: Attachment[];
  // Files in the thread's folder the bot shows the user, such as an image it made.
  // `text` says which in plain words, for a GUI that doesn't draw them.
  files?: Attachment[];
  // The message it replies to, as that said when it was quoted.
  replyTo?: Quote;
  // Another conversation's message it passes on.
  forwarded?: Forwarded;
  // The emoji the user reacted to it with, in the order they picked them.
  reactions?: string[];
  // The user changed what it says since sending it.
  edited?: boolean;
  // A later append to the conversation need not include this edit yet.
  editedAt?: number;
  // A text the bot wrote for the user to send, shown as a card with Send and
  // Don't send (`draft.decide`). `text` says the same in plain words, for a
  // GUI that doesn't know it.
  draft?: Draft;
  // What a feature shows in it for the user to decide (`card.decide`), each a
  // card of its kind. `text` says the same in plain words, for a GUI that
  // doesn't know the kind.
  cards?: Card[];
  // What the user said of parts of something a feature shows, sent with it.
  // Of one sent with no words of its own, `text` says them (`commentsText`),
  // for a GUI that doesn't know them.
  comments?: Comment[];
  // It shows what the user did themselves, so it isn't news to them.
  known?: boolean;
  // Who sent it and who it went to, for one another bot of the user's sent
  // here, or one sent to it, while they had several.
  from?: { name: string };
  to?: { name: string };
};

// What the user said of one part of something a feature shows, such as a chart
// of a page: the part as they know it (`on`), what they said, and what tells
// the bot alone which part it is.
export type Comment = {
  feature: string;
  on: string;
  text: string;
  part: string;
};
export const commentsText = (comments: Comment[]) =>
  comments.map(({ on, text }) => `${on}: ${text}`).join("\n");

// Something a feature shows in a thread's conversation for the user to decide,
// such as a routine it suggests or an action it asks leave for: `waiting` for
// them, then `done`, as one that only shows something is from the start.
// `data` is its kind's own, as that feature's window
// draws it; `text` says it, and what came of it, in plain words, for a
// window that doesn't know the kind and for the bot's next run.
export type Card<D = unknown> = {
  id: string;
  kind: string;
  state: "waiting" | "done";
  // What the user chose, once they did.
  choice?: string;
  // When it came to this state, later than the one before.
  at: number;
  text: string;
  data: D;
};

// What a thread whose cards wait says of itself.
export const cardsWaiting = (cards: number) =>
  cards === 1
    ? "A card waits for your answer"
    : `${cards} cards wait for your answer`;

// A text to send from the user's Messages, which leaves only once they press
// Send. It is `waiting` for them, then `notSent`, or `sending` until the Mac
// that sends it says how it went: `sent`; `failed`, not sent, for `error`,
// which they may send again; or `unsure`, as when that Mac stopped while
// sending it, which is never sent again.
export type Draft = {
  kind: "imessage";
  // Who it goes to, as the user's Contacts name them, else their number or
  // address; a group by its name, or everyone in it.
  to: string;
  // Their number or email address; null for a group.
  address: string | null;
  // The conversation it goes to, by its id in Messages; null for someone the
  // user has none with yet.
  chat: string | null;
  text: string;
  // The Mac that sends it, by its host's id.
  hostId: string;
  state: "waiting" | "notSent" | "sending" | DraftOutcome["state"];
  // When it came to this state, later than the one before.
  at: number;
  error?: string;
  // Where Multiwork shows it, for one written while answering Multiwork.
  multiwork?: DraftMail;
};
// The account that asked and the wake that did, whose one email there the
// draft is under; that email's id, once it is sent; and the `at` of what
// Multiwork last took of the draft.
export type DraftMail = {
  account: string;
  wake: string;
  mail?: string;
  told?: number;
};
export type DraftOutcome = {
  state: "sent" | "failed" | "unsure";
  at: number;
  error?: string;
};

// Whether the user has yet to send a draft or not.
export const undecided = (draft: Pick<Draft, "state"> | undefined) =>
  draft?.state === "waiting" || draft?.state === "failed";

// Whether one copy of a draft says more than another: one sent was sent, else
// the one that changed last. Never both of each other, so two servers that
// merge their copies end with the same, and so does an app that has two.
export const furtherDraft = (
  a: Pick<Draft, "at" | "state">,
  b: Pick<Draft, "at" | "state"> | undefined,
) => !b || (b.state !== "sent" && (a.state === "sent" || a.at > b.at));

// Why the user cannot decide a draft now, as its card's buttons say it. The
// server writing the thread keeps what they decide, so one that can't be seen
// holds both; the draft's own Mac sends it, as a server, so one that is away or
// has server mode off holds Send.
export const draftHolds = (
  { hostId }: Pick<Draft, "hostId">,
  { server }: Pick<Thread, "server">,
  hosts: Pick<Host, "id" | "name" | "online" | "protocol" | "serves">[],
): { decline: string | null; send: string | null } => {
  if (!hosts.some(({ id }) => id === server)) {
    const held = "The computer running this thread can't be reached.";
    return { decline: held, send: held };
  }
  const mac = hosts.find(({ id }) => id === hostId);
  return {
    decline: null,
    send: !mac
      ? "The Mac that sends it isn't online."
      : !mac.online
        ? `${mac.name} sends it, and isn't online.`
        : mac.protocol < protocol
          ? `${mac.name} sends it. Update Multibot there.`
          : !mac.serves
            ? `${mac.name} sends it. Turn on server mode there.`
            : null,
  };
};

// A conversation with one of its drafts as the user decided it, once a
// server took that, unless the draft has moved on since.
export const withDecided = <T extends { messages: Message[] }>(
  conversation: T,
  messageId: string,
  { at }: Pick<Draft, "at">,
  send: boolean,
): T => ({
  ...conversation,
  messages: conversation.messages.map((each) =>
    each.id === messageId && each.draft?.at === at
      ? {
          ...each,
          draft: { ...each.draft, state: send ? "sending" : "notSent" },
        }
      : each,
  ),
});

// What became of a draft, which its card says after who it is to; null while
// it is undecided.
export const draftOutcome = ({ at, state }: Pick<Draft, "at" | "state">) => {
  if (state === "notSent") return "Not sent";
  if (state === "sending") return "Sending";
  if (state === "unsure") return "It may not have been sent. Check Messages.";
  if (state !== "sent") return null;
  const date = new Date(at);
  const time = date.toLocaleTimeString(undefined, {
    hour: "numeric",
    minute: "2-digit",
  });
  return date.toDateString() === new Date().toDateString()
    ? `Sent ${time}`
    : `Sent ${date.toLocaleDateString(undefined, { day: "numeric", month: "short" })}, ${time}`;
};

// What a thread whose drafts wait says of itself.
export const draftsWaiting = (drafts: number) =>
  drafts === 1
    ? "A text waits for you to send it"
    : `${drafts} texts wait for you to send them`;

export type Quote = {
  messageId: string;
  role: Message["role"];
  // Who sent it, when another bot of the user's did (`Message.from`).
  from?: string;
  text: string;
};
export type Forwarded = { author: string; text: string };

// The reactions a message offers.
export const quickReactions = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

// A message's reactions with `emoji` added, or taken back if it was there.
export const toggleReaction = (reactions: string[] = [], emoji: string) => {
  const next = reactions.includes(emoji)
    ? reactions.filter((each) => each !== emoji)
    : [...reactions, emoji];
  return next.length ? next : undefined;
};

// A file on its way to a thread, its bytes in base64.
export type Upload = { name: string; type: string; data: string };

// How many files a message carries, and how large each may be.
export const uploadLimits = { count: 10, bytes: 25 * 1024 * 1024 };

// The user's bot: who answers in each of their threads. Every server knows it.
export type Bot = {
  name: string;
  hue: number;
  accessories: Accessories;
  // What the user has it go by in every thread.
  instructions: string;
  voice: VoiceSettings;
  // Its main thread, by id, which is always there.
  main: string;
};
export type BotChange = Partial<Omit<Bot, "main">>;

// One of its conversations, with files, routines and a whiteboard of its own.
export type Thread = {
  id: string;
  // The server running it now, or that would run it.
  server: string;
  // Null for the main one, and until it is named.
  title: string | null;
  // What it is drawn with, by its name in `src/shared/icons.ts`; none for the
  // main one, and until it has one.
  icon?: string;
  // What the user has the bot go by in this one alone.
  instructions: string;
  createdAt: number;
  // Pinned to the top of every client's sidebar, and when.
  pinnedAt: number | null;
  // The server it runs on, waiting while that is offline; null for any.
  runsOn: RunsOn | null;
  last: Message | null;
  // How many of its drafts wait for the user to send them or not, and how many
  // of its cards for them to decide.
  drafts: number;
  waiting: number;
} & ThreadStatus;

export type Routine = {
  id: string;
  title: string;
  instructions: string;
  schedule: Schedule;
  // What starts it, when `schedule` alone doesn't say: that is then the first
  // time among them, or a webhook, for a GUI that doesn't know them.
  triggers?: Trigger[];
  enabled: boolean;
  nextRunAt: number | null;
  // When it was set; none for one from before protocol 8.
  madeAt?: number;
};

export type ThreadFile = { path: string; size: number; modifiedAt: number };

// A webhook routine's webhook as the user sees it: where it is called, who
// calls it, the secret that sender proves itself with (null until the user
// pastes the sender's own), and whether the relay has it as it is.
export type Webhook = {
  url: string;
  sender: Sender;
  secret: string | null;
  registered: boolean;
};

export type ThreadDetail = {
  thread: Thread;
  messages: Message[];
  // What the bot wrote last of what it has in progress, shown after its
  // messages.
  recap: string | null;
  routines: Routine[];
  // Its webhook routines' webhooks, by routine, for the user to copy: never
  // in what the bot sees.
  webhooks: Record<string, Webhook>;
  // Its routines' newest runs, newest first, by routine; left out with none.
  runs?: Record<string, RoutineRun[]>;
  // What is in its folder.
  files: ThreadFile[];
  // The shell commands it ran most recently, newest last.
  commands: string[];
};

// What a client asks the servers, its own or another's over the tailnet:
// a thread's go to the server that writes it.
export type Commands = {
  "threads.list": {
    args: Record<never, never>;
    result: { bot: Bot; threads: Thread[] };
  };
  "bot.update": { args: BotChange; result: null };
  "thread.get": { args: { threadId: string }; result: ThreadDetail | null };
  // A new thread, or the one there is with the id given, so that asking again
  // makes no other.
  "thread.create": {
    args: { id?: string; title?: string };
    result: Thread;
  };
  // A bot brought over from Grok Bot, as a thread: it sets up what its recipe
  // holds beyond its name and instructions on its first run.
  "thread.import": { args: { recipe: GrokRecipe }; result: Thread };
  // The main thread has no title, icon or instructions but the bot's own.
  "thread.update": {
    args: {
      threadId: string;
      title?: string;
      icon?: string;
      instructions?: string;
      pinned?: boolean;
      runsOn?: RunsOn | null;
    };
    result: null;
  };
  // Any but the main one.
  "thread.delete": { args: { threadId: string }; result: null };
  "thread.send": {
    args: {
      threadId: string;
      text: string;
      uploads: Upload[];
      board?: true;
      boardAt?: [number, number];
      // The id of the message of this conversation it replies to.
      replyTo?: string;
      forwarded?: Forwarded;
      comments?: Comment[];
    };
    result: Message;
  };
  "thread.stop": { args: { threadId: string }; result: null };
  "message.react": {
    args: { threadId: string; messageId: string; emoji: string };
    result: null;
  };
  // Only the user's own messages are edited and deleted.
  "message.edit": {
    args: { threadId: string; messageId: string; text: string };
    result: null;
  };
  "message.delete": {
    args: { threadId: string; messageId: string };
    result: null;
  };
  // The user sends a message's draft, or doesn't. It settles once that is
  // kept; how the sending went shows in the draft.
  "draft.decide": {
    args: { threadId: string; messageId: string; send: boolean };
    result: null;
  };
  // The server writing a thread asks the Mac of a draft the user sent to send
  // it: it does so once however often it is asked, only a draft its own copy
  // of the conversation has as `sending`.
  "draft.send": {
    args: { hostId: string; threadId: string; messageId: string };
    result: DraftOutcome;
  };
  // The user decides a message's card: `choice` is one its kind offers, and
  // `input` what they entered with it. It settles once its feature has done
  // what that takes and the card is kept; one decided already settles for
  // the same choice, and fails for another.
  "card.decide": {
    args: {
      threadId: string;
      messageId: string;
      cardId: string;
      choice: string;
      input?: unknown;
    };
    result: null;
  };
  // A command of a feature's, by the feature's name and its own: about a
  // thread, which goes to the server writing it, or about none, which the server
  // `hostId` names answers, else any that knows the feature. Each feature
  // types its own (`FeatureCommands`).
  feature: {
    args: {
      feature: string;
      name: string;
      threadId?: string;
      hostId?: string;
      input?: unknown;
    };
    result: unknown;
  };
  // A voice chat: on ChatGPT, the thread's host places the call for the
  // window's WebRTC offer and answers with the call's. On the user's own
  // models there is no offer: the window sends what the user says with
  // voice.hear and plays what voice.listen brings.
  "voice.start": {
    args: { threadId: string; sdp: string | null };
    result: { callId: string; sdp: string | null };
  };
  "voice.stop": { args: { threadId: string; callId: string }; result: null };
  // Something the user said, as WAV in base64.
  "voice.hear": {
    args: { threadId: string; callId: string; audio: string };
    result: null;
  };
  // The next thing the bot says, as audio in base64; none when it says
  // nothing for a while, and ended once the call is over.
  "voice.listen": {
    args: { threadId: string; callId: string };
    result: { clip: { audio: string; type: string } | null; ended: boolean };
  };
  // Watching a server's screen: it answers the window's WebRTC offer.
  "screen.view": {
    args: { hostId: string; sdp: string };
    result: { session: string; sdp: string };
  };
  "screen.close": { args: { hostId: string; session: string }; result: null };
  "routine.enable": {
    args: { threadId: string; routineId: string; enabled: boolean };
    result: null;
  };
  // Who calls a webhook routine, or the secret of a sender that makes its
  // own, which the user pastes.
  "routine.webhook": {
    args: {
      threadId: string;
      routineId: string;
      sender: Sender;
      secret?: string;
    };
    result: null;
  };
  // A file of the thread's, base64.
  "file.read": { args: { threadId: string; path: string }; result: string };
  // The whiteboard the bot and the user draw on: its elements, and the ids
  // of its images' files, each read once by `whiteboard.file`.
  "whiteboard.get": {
    args: { threadId: string };
    result: { elements: BoardElement[]; files: string[] };
  };
  // The board as the bot sees it, a PNG in base64, for a window that does
  // not draw it itself, such as the phone's; null while nothing is drawn.
  "whiteboard.image": { args: { threadId: string }; result: string | null };
  // The elements a window changed, merged into the board.
  "whiteboard.save": {
    args: { threadId: string; elements: BoardElement[] };
    result: null;
  };
  "whiteboard.file": {
    args: { threadId: string; id: string };
    result: BoardFile;
  };
  // An image's file a window added, as Excalidraw gives it.
  "whiteboard.addFile": {
    args: {
      threadId: string;
      file: { id: string; mimeType: string; dataURL: string };
    };
    result: null;
  };
};

// A feature's commands, by name: what each takes and answers.
export type FeatureCommands = {
  [name: string]: { input: unknown; result: unknown };
};

export type CommandName = keyof Commands;
export type Command = {
  [K in CommandName]: { type: K } & Commands[K]["args"];
}[CommandName];
export type ResultOf<K extends CommandName> = Commands[K]["result"];

// Something about the threads changed: one of them, only its whiteboard, or
// the bot or which threads there are; or, with `sharedId` for its thread, what
// a feature keeps in the folder they share, by the feature's name.
export type Change = {
  threadId: string | null;
  whiteboard?: true;
  // A partial answer on the board. No thread or scene reload is needed.
  boardText?: string;
  feature?: string;
};

export type AccountState = {
  signedIn: boolean;
  email: string | null;
  // A sign-in waiting for its code to be entered.
  pending: { code: string; url: string } | null;
};

// The models this computer's user hosts, each a server behind an
// OpenAI-style API, in lists with ChatGPT's place ("chatgpt") — and Grok's
// ("grok") for the bot — among them: the bot's models, which it tries in order;
// the voice's transcription and speech models; and those that make images and
// videos for the bot, tried in order, without ChatGPT for videos, as it makes
// none. A voice chat runs on ChatGPT's voice when it comes first, else on the
// user's models once there is one of each kind, which hearing and speaking each
// try in order.
export type ModelList = "bots" | "voice" | "images" | "videos";
export type OwnModelKind =
  | "bots"
  | "transcription"
  | "speech"
  | "images"
  | "videos";
export type OwnModel = {
  id: string;
  kind: OwnModelKind;
  model: string;
  address: string;
};
export type BuiltInModel = "chatgpt" | "grok";
export type OwnModelsState = {
  bots: (OwnModel | BuiltInModel)[];
  voice: (OwnModel | "chatgpt")[];
  images: (OwnModel | "chatgpt")[];
  videos: (OwnModel | "chatgpt")[];
};
// The context window a chat model is taken to have when neither the user
// nor its server says.
export const defaultContextWindow = 128_000;
// What connecting a model takes: the server's address, the model's id
// (the server's first when blank), its key, when it takes one, and for a
// chat model its context window in tokens (the server's when blank).
export type OwnModelInput = {
  address: string;
  model: string;
  key: string;
  window: string;
};

// The Multidesktop client this server's runtime carries, through which its
// the bot uses its screen: its version, null in a runtime without one; and the
// user's other computers they reach through Multidesktop's cloud, null until
// m11 is signed in to it.
export type MultidesktopState = {
  version: string | null;
  computers: string[] | null;
  // Stable Multidesktop ids keyed by the names the tools accept.
  desktopIds?: Record<string, string>;
  signingIn: boolean;
};

// Whether this computer's bot reads the user's Messages and writes texts for
// them to send: it can't be had here (`none`), as on a computer that isn't a
// Mac or isn't a server; the user hasn't allowed it (`off`); macOS has yet to
// be told to let Multibot Messages read them (`needsDisk`, its Full Disk
// Access) or send from Messages (`needsMessages`); or they do (`ready`).
export type ImessageState =
  | "none"
  | "off"
  | "needsDisk"
  | "needsMessages"
  | "ready";

// This computer's Chrome, in which its bot uses tabs of their own through
// the Multibot extension: whether it was set up, and whether the extension
// is connected.
export type ChromeState = { setUp: boolean; connected: boolean };

// An app this computer's bot reaches through Composio, by Composio's slug:
// connected, never connected, or connected once and needing a new sign-in.
export type Plugin = {
  slug: string;
  name: string;
  logo: string | null;
  status: "connected" | "notConnected" | "needsReconnecting";
};

export type PluginsState = {
  // Whether this computer has a Composio key.
  composio: boolean;
  // The apps whose sign-ins are open in the browser, by their slugs.
  connecting: string[];
};

export type PairingState = {
  // This computer's pairing code, in groups.
  code: string;
  // The user's computers whose Multibot holds another code, by their names
  // on the tailnet.
  unpaired: string[];
};

export type ChannelName = "stable" | "nightly";

// This computer's link to the user's Multiwork, whose bot is this one:
// Multiwork wakes it by mail it sees, and it answers by mail there.
// `userId` is the Multiwork account the link acts as, by its WorkOS user
// id; `email` is its email as Multiwork last named it.
export type MultiworkState = {
  // The account linked, once Multiwork took this computer's bot.
  linked: { url: string; email: string; userId: string } | null;
  // A link waiting for the user to allow it in their browser, then for
  // Multiwork to take this computer's bot the first time.
  linking: "browser" | "publishing" | null;
  // Taking this computer's bot off Multiwork, to unlink it.
  unlinking: boolean;
  // Why linking, publishing the bot or unlinking failed last, or why
  // Multiwork dropped the link.
  error: string | null;
};

// What the runtime tells every GUI about this computer and the user's.
export type RuntimeState = {
  // The runtime's release, 0.0.0 for a build from source.
  version: string;
  // This computer's user, by name.
  user: string;
  // This computer first.
  hosts: Host[];
  chatgpt: AccountState;
  grok: AccountState;
  ownModels: OwnModelsState;
  plugins: PluginsState;
  pairing: PairingState;
  // Multibot Cloud, turned on for the user's computers: `online` while this
  // one reaches it.
  cloud: "off" | "offline" | "online";
  tailscale: "running" | "stopped" | "missing";
  multidesktop: MultidesktopState;
  chrome: ChromeState;
  imessage: ImessageState;
  multiwork: MultiworkState;
  // Why the runtime hasn't started, while it waits; null once it has. A
  // Multibot app from before the runtime is open and runs the threads itself
  // (`appOpen`), or, for a few seconds after the runtime starts, one is open that
  // may turn out to be a later one, which connects. Everything else is empty
  // meanwhile, and other commands are refused.
  waiting: { appOpen: boolean } | null;
  // Whether this computer tells us which features are used and what fails.
  analytics: boolean;
};

// What a GUI asks the runtime, each settling with its result.
export type Runtime = {
  state: () => RuntimeState;
  call: <K extends CommandName>(
    command: { type: K } & Commands[K]["args"],
  ) => ResultOf<K>;
  // Makes this computer a server, or only a client once another server has
  // every thread.
  setServer: (on: boolean) => void;
  signIn: () => void;
  signOut: () => void;
  signInGrok: () => void;
  signOutGrok: () => void;
  // Takes another computer's pairing code, or makes a new one (null).
  pair: (code: string | null) => void;
  // Turns Multibot Cloud on for the user's computers, with an invite and the
  // Anthropic API key its threads run on, or gives it another key.
  turnOnCloud: (invite: string, key: string) => void;
  changeCloudKey: (key: string) => void;
  // Turns it off for all of them, once one of them has every thread.
  turnOffCloud: () => void;
  // The models a server serves, with the context window it says each has,
  // for the model and context window fields to suggest.
  servedModels: (
    address: string,
    key: string,
  ) => { id: string; contextWindow: number | null }[];
  // Checks the server answers before keeping it, unless its attempt is
  // cancelled first; settles with the kept model's id.
  connectModel: (
    kind: OwnModelKind,
    input: OwnModelInput,
    attempt: string,
  ) => string;
  cancelConnectModel: (attempt: string) => void;
  disconnectModel: (id: string) => void;
  // A list of models in a new order, by id ("chatgpt" for ChatGPT, "grok" for
  // Grok).
  orderModels: (list: ModelList, order: string[]) => void;
  // Checks a Composio key works before keeping it; an empty one removes it.
  setComposioKey: (key: string) => void;
  // A page of the apps Composio offers, or only those connected.
  plugins: (query: {
    search: string;
    cursor: string | null;
    connected: boolean;
  }) => {
    plugins: Plugin[];
    cursor: string | null;
  };
  // Asks for the app's sign-in, which the runtime has a GUI open (`open`).
  connectPlugin: (slug: string) => void;
  disconnectPlugin: (slug: string) => void;
  // Asks the system to let the bot see and use this computer's screen.
  allowScreen: () => void;
  // Lets the bot read the user's Messages and write texts for them to send, or
  // shows what macOS still needs told: opens the setting, or has it ask.
  allowImessage: () => void;
  // Sets this computer's Chrome up for the extension: the folder Chrome
  // loads it from, for the GUI to show.
  setUpChrome: () => string;
  // Signs m11 in to Multidesktop's cloud, so the bot reaches the user's other
  // computers.
  signInMultidesktop: () => void;
  // Links this computer to the user's Multiwork, opening its sign-in in
  // the browser (`open`), and settles once they allow it: a Multiwork app
  // names its origin and the account it is signed in as (its WorkOS user
  // id, and its email for messages), and the link is made, replacing the
  // one before, only as that account; Multibot's own app names none, for
  // the runtime's own Multiwork as whoever allows it. Or unlinks it, a link
  // being made included, which takes its bot off Multiwork.
  linkMultiwork: (to?: { url: string; userId: string; email: string }) => void;
  unlinkMultiwork: () => void;
  // The bots of Grok Bot's app on this computer, to bring over.
  grokBots: () => GrokRecipe[];
  setAnalytics: (on: boolean) => void;
  // The feature flags on in the GUI, by id, which analytics and log records
  // name. The first report of a launch means a GUI opened.
  setFlags: (flags: string[]) => void;
  // What the GUI asking can do beyond its protocol, by name, as a runtime
  // says of itself (`Host.can`): the features it has a window for.
  windowCan: (names: string[]) => void;
  // An action the user took in a GUI alone, and whether it worked.
  track: (action: string, succeeded: boolean) => void;
  // What a GUI failed at, for analytics: never its message.
  reportError: (scope: string, msg: string, error: unknown) => void;
  // Render on this computer even if another one keeps the thread.
  typeset: (source: string) => Typeset;
  // Where a thread's file, or its folder without `path`, is on this computer
  // when it is a server, for a GUI to open; null on a computer that only
  // shows the threads, which reads the file with `file.read` instead.
  localPath: (threadId: string, path: string | null) => string | null;
  // The GUI draws a board from { elements, files } or typesets { typst }
  // without a window. The former returns a base64 PNG, the latter Typeset.
  registerRenderer: (command: string[], supports?: { typst: true }) => void;
  // Installs the newest release, which the runtime then moves to at once:
  // its own channel's, or for a GUI that needs a newer protocol than this
  // runtime speaks, the GUI's channel's. Refused when no release newer than
  // this one is out and this one is older than the GUI needs. A GUI of any
  // protocol may ask this.
  update: (request?: { channel: ChannelName; protocol: number }) => {
    latest: string;
    available: boolean;
  };
  // Stops the runtime, as `multibots down` does after the login service.
  quit: () => void;
};
export type Method = keyof Runtime;
export type Args<M extends Method> = Parameters<Runtime[M]>;
export type Result<M extends Method> = ReturnType<Runtime[M]>;

// What the runtime tells GUIs as it happens: its state, a change to the
// threads, and a page for the user to open in the browser, such as a sign-in.
export type RuntimeEvents = {
  state: RuntimeState;
  change: Change;
  open: string;
};
