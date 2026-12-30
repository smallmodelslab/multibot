# Multibot

One bot that runs on your own computers, on your ChatGPT or Grok subscription or
models you host. It has a main thread and as many more as you want, each with
its own conversation, files, routines that wake it on a schedule, when their
webhook is called, or when an app or a web page changes, and the computer it
runs on; and one memory, one set of skills and the same apps in all of them. The
only other bots are those a team shares.

No service of ours runs it. Any of the user's computers running Multibot can be
a server, which keeps a copy of every thread and runs them with its own ChatGPT
or Grok sign-in or the models it connects; Settings turns server mode off on the
rest, which then only show the threads, as the phone does. Computers find each
other over Tailscale and talk directly, so a laptop chats in the threads its
always-on desktops run, and they run their routines while it sleeps. Threads
outlive any server: a run goes on from its last step on another one. Multibot
Cloud, in private testing, is a server we host, for those who turn it on.

## Coming from Multibots or OpenBots

An installed Multibots updates itself to Multibot. Multibots had several bots;
now there is one, and each bot the user had is a thread of it, with its
conversation, files, memories and routines, and the instructions it had as the
thread's own. The bot is the one they picked as their primary bot, or their
oldest: its name, look and voice are the bot's, and its conversation the main
thread. Group chats are gone. The copies of bots the user shared stay where they
are until the user stops sharing them, in that thread's details.

Every server has to be updated, as servers of the two releases don't talk to
each other.

On macOS, OpenBots can't update itself, as its bundle ID was another. Quit it on
every server, install Multibot once from
[multibots.ca](https://multibots.ca/docs/), and remove only the old application
bundle. Linux's OpenBots updates itself.

The data folder stays `OpenBots`, whatever the app has been called: in
`~/Library/Application Support` on macOS, `%APPDATA%` on Windows and
`$XDG_CONFIG_HOME` (normally `~/.config`) on Linux. The bundle ID
`com.multibots`, the Chrome extension's key and native host, the protocol
between servers and the relay's namespaces keep their names too, as what is
installed goes by them.

## Download and install

Multibot runs on Apple silicon Macs, x64 Windows and x86-64 Linux. There is no
Intel Mac version yet. On Windows, the bot can't use Chrome yet.

- [macOS, Apple silicon](https://wrkrsh.com/download/multibots/mac): open the
  disk image and drag Multibot to Applications.
- [Windows, x64](https://wrkrsh.com/download/multibots/windows): run the
  installer. It installs Multibot for you alone, with no administrator rights.
- [Linux, x86-64](https://wrkrsh.com/download/multibots/linux): make the
  AppImage executable and run it.

  ```sh
  chmod +x multibot-*-linux-x86_64.AppImage
  ./multibot-*-linux-x86_64.AppImage
  ```

The links always give the newest release. Each installer's SHA-256 is in the
[release catalog](https://downloads.wrkrsh.com/multibots/channels/stable.json).

Then, as the [install guide](https://multibots.ca/docs/) covers in more
detail:

1. In Settings, sign in to ChatGPT or Grok, add models you host, or any
   combination.
2. To use the bot from more than one computer, install
   [Tailscale](https://tailscale.com/download) on each, signed in as the same
   Tailscale user, and copy the pairing code from one computer's Settings into
   the others.
3. On macOS, allow what Multibot asks for: Local Network, to reach Multibot on
   your other computers (until it is allowed, they cannot connect); the
   microphone, when you start a voice chat or dictate; and, for the bot to see
   and use the screen, Screen Recording and Accessibility for Multidesktop
   Bridge, which the Computer tab asks for. For the bot to read and write your
   iMessages, Allow under Messages in Settings opens Full Disk Access, where you
   turn on Multibot Messages; macOS then asks whether it may use Messages.

## How it works

- **The app** (`app`) is the window: a native program in Rust, drawn with
  [GPUI](https://www.gpui.rs), the same on macOS, Windows and Linux. The main
  thread and the others are in the sidebar, then the conversation, and the
  thread's details beside it. It keeps nothing of the threads: it installs and
  starts the runtime, asks it for everything, and can be closed.
- **The runtime** (`src/runtime`) is everything but the window: one `multibots`
  executable, built with `bun build --compile`, that starts at login and keeps
  the bot running with every window closed. The app installs it from the release
  catalog the first time it opens, showing what it is doing, and the runtime
  then updates itself as the monorepo's `docs/self-update.md` describes, moving
  to a new release once no thread is running. A newer app also stages its
  matching runtime on the same channel, since features such as board prompts
  can arrive without a protocol change. When channels differ, Settings →
  Updates offers to switch the shared runtime. Only a manual `multibots install`
  retries a release that failed to start. Its commands: `multibots up`
  registers it as a login service (a LaunchAgent, a systemd user unit, or a
  Windows logon task) and starts it; `down` stops and removes that; `status`;
  `update [--check]`; `run`, which the service runs. Windows reach it over a
  socket in the data folder (a named pipe on Windows), never a TCP port, with
  the token beside it that only the user can read;
  [`packages/multibots-runtime`](packages/multibots-runtime/README.md) holds the
  protocol, the connection and the install, for any app that uses it, and
  `app/crates/client` is the same in Rust. Each window says which protocol it
  speaks, and one that needs a newer runtime has it update first. The runtime is
  also Chrome's native messaging host.
- **The bot** (`src/runtime/identity.ts`) is one: its name, look, voice and
  instructions are in `identity.json`, in the folder its threads share. Two
  servers that had yet to meet each have a bot, and keep the older once they do;
  the other's main thread becomes a thread like any other, with the instructions
  it had.
- **Threads** live in each server's data folder, one folder each under
  `bots/<id>`: `bot.json`, with its title and instructions, the visible
  `messages.json`, the model's `context.json`, with its older turns, which no
  model is sent again, in `history/`, `routines.json`, its webhooks, its
  whiteboard, and `files/`, the thread's folder. The bot's shell starts there
  and what it keeps there is the thread's library, but for what the user sent
  it, in `files/attachments/`; the model sees the newest four images and reaches
  the rest by path. `messages.json` also keeps the recap the bot last wrote with
  `write_recap` of what it has in progress, shown as plain text after its newest
  message. The main thread is always there; the user starts others, which the
  bot names once it is clear what they are for. In each it knows of the rest,
  how they are doing and, with `read_thread`, what was said there. It also
  manages them for the user (`src/runtime/features/threads.ts`): it starts one,
  with work for it if they like, hands work to one, and changes a name, icon,
  instructions or pin. Deleting threads the user didn't name asks them first, as
  the review of any action does. A model then picks each named one an icon
  no other has (`src/runtime/features/icons.ts`), which the user can change.
- **Memory** (`src/runtime/features/memory.ts`) is what the bot saved with
  `remember`, deciding what is worth it: the user's preferences, the rules they
  gave it, facts, and a dated log of its work, in the folder the threads share,
  so what it learns in one it knows in all. Each run is told it, the newest
  first as room allows, and finds the rest with `search_memory`. The user sees,
  corrects and removes it by asking. Import in Settings gives what another AI
  assistant knows about the user to the bot, in its main thread.
- **Servers** (`src/runtime/replica.ts`) each keep every thread's folder. One
  server writes a thread at a time and sends each file it changes to the others
  at once, with its version: when it was written, and by which server. The one
  holding a thread while it runs or is in a voice chat writes it; an idle one is
  written by the server its id picks among those online, and one woken then goes
  to the server holding the fewest of those with a model to run it on
  (`src/runtime/threads.ts`). Each time a server is given a thread, its run
  state's term goes up, and outranks the time a copy was written, so a server
  that held it before cannot write over the one holding it now. Every command
  for a thread goes to its writer, and a window asks any server. A server that
  goes away leaves its threads to the others, which go on from each run's last
  saved step. Two servers that meet, as when one comes back, each take what the
  other wrote meanwhile, and one that comes back takes it before it runs
  anything; one that comes back while none of them is online cannot know what
  they did, and may run a step again. Servers that cannot reach each other both
  run a thread until they meet, and its conversation then keeps what each said.
  A server a copy fails to reach gets no later one until it is handed what it
  missed, each thread's library before its own files, so it never has a step
  without the files that step made. Packages in `node_modules` and files over
  200 MiB stay on the server that has them, and no copy writes over such a file.
  Each server also sends on, every minute, what changed in its threads'
  libraries without a run, as what a shell left running writes. Turning server
  mode off hands every thread to the servers online first; the last server
  cannot be turned off, nor one whose threads keep files over 200 MiB until the
  user moves them out.
- **Where a thread runs** is any server, or the one the user picks under Runs on
  in its details (`runsOn`). One with a server picked is written and run there
  while that is online, and waits while it isn't. Others prefer the user's
  computers: Multibot Cloud writes them only while no computer is online, and
  runs them only while none that is has a model.
- **Multibot Cloud** ([`relay/src/cloud.ts`](relay/src/cloud.ts)) is a server on
  the internet, one Cloudflare Durable Object for each user's, in the relay's
  Worker. It runs the runtime's own `Threads`, `Replica` and tools, on Claude
  with the user's Anthropic API key (`src/runtime/claude.ts`), its disk the
  object's SQLite storage and its clock alarms, so nothing runs while nothing
  happens and a run goes on from its last step after a restart. A thread's shell
  there is a Linux sandbox at E2B, the user's own, which starts for its first
  command, is kept paused between them, and has the thread's folder brought up
  to date before each and taken back after (`relay/src/shell.ts`). Files over 10
  MB stay on the server or in the sandbox that has them. It has no voice chats,
  Chrome, screen, iMessage, Composio or Multiwork, and reaches the user's
  computers only as a server does, not their shells. Settings turns it on with
  an invite and a key, and every paired computer then keeps a WebSocket to it
  (`src/runtime/cloudLink.ts`), signed as between computers; those that can't
  reach each other over Tailscale talk through it. Turning it off deletes all it
  keeps, once one computer has every thread. The phone reaches it only through a
  computer.
- **A team bot** ([`relay/src/team.ts`](relay/src/team.ts)) is a bot of its own,
  shared with other people: a Durable Object of its own in the relay's Worker,
  with no pairing code and no link to any computer, so nothing anyone asks of it
  runs as a person on their machine. Its owner makes it with an invite to
  Multibot Cloud and the Anthropic key that pays for everyone, and invites each
  member by a link of their own, good once. Joining trades the link's secret for
  a code the member's Multibot makes, which the owner never sees; each person
  asks at their own address, signing with their own code as one computer does to
  another, and what they may ask is a list (`TeamAsks`,
  `src/shared/features/team.ts`), the owner's apart. Each person has a chat of
  their own, hidden from everyone else, its owner included: to the runtime's
  `Threads` each chat is a thread, with its own conversation, routines,
  whiteboard and folder, and a request names none, as it is always answered from
  the asker's. A chat's shell is a sandbox of that chat's alone, with its folder
  and never a conversation; leaving or being removed deletes the chat and its
  sandbox. It has Multibot Cloud's limits (`relay/src/hosted.ts`), and only the
  features it names, so none shows a chat the others. It learns for everyone
  with `teach_team` (`relay/src/lessons.ts`): what its owner tells it every
  chat's instructions have at once, and what comes from a member, or from a
  routine, waits, seen by the owner alone, until they approve it. The user's
  servers keep which team bots they are in and the codes, sealed, pass on what a
  window asks of one, as of any thread, and hear of its changes over a WebSocket
  while a window shows them (`src/runtime/features/team.ts`).
- **The agent** (`src/runtime/threads.ts`) runs in a server's runtime with the
  AI SDK on Codex's Responses endpoint (`src/runtime/codex.ts`), on GPT-6.3
  Astra where the ChatGPT account offers it and else its best model
  (`src/runtime/chatgpt.ts`), on Grok's subscription Responses proxy
  (`src/runtime/xai.ts`, `src/runtime/grok.ts`), and the user's own models, in
  the fallback order Settings sets: each model call goes to the first that
  answers (`src/runtime/fallback.ts`), so a run that loses ChatGPT midway
  carries on with the next. A model further down is had only when a call reaches
  it, and gets as much of the conversation as fits its own window. It has a
  shell on its server, and, through Multidesktop, on the user's other computers,
  and web search on ChatGPT (`src/runtime/tools.ts`). A run sends the newest
  turns that fit, at most about half the first model's window, and leaves out
  its oldest tools' results once its own steps would not; messages that arrive
  during a run wait for the next one. A shell command is done when its shell
  exits, so what it starts in the background goes on. A run saves each step as
  it finishes, with its inbox and its reply, so if the runtime quits or crashes,
  or its server goes, it goes on from its last finished step: nothing is lost or
  said twice, but a tool call in flight at that moment may run again.
- **Routines** are the bot's own instructions with what starts them, up to
  eight triggers each: times, a webhook, what a feature says happened, and a
  watch, which looks at a page, the answer of a tool that only reads, or a
  command's output on an interval, with no model, and starts the routine once
  that changes
  (`src/runtime/features/triggers.ts`). What is there at the first look counts
  as seen, and so does what changes while the routine is paused. A trigger but
  a time may be narrowed, to what meets conditions on its fields, and to what
  fits a description, which a model checks before a run starts; what it can't
  check starts the routine, the bot told so. One routine starts 200 runs an
  hour and all of them 300, and scheduled ones are five minutes apart; a run
  past that fails and isn't tried again. Each routine keeps its last 20 runs,
  and how each ended, in the write the run itself is saved in.
- **Webhooks** wake routines from elsewhere, such as admin.wrkrsh.com's alerts.
  With nothing of its own on the internet, Multibot takes them at a relay, a
  Cloudflare Worker and Durable Object at hooks.wrkrsh.com
  ([`relay`](relay/src/index.ts)), which holds each request until the server
  writing the thread takes it over a WebSocket, so none is lost while no server
  listens. Opening the routine from the thread's details, the user copies its
  URL and picks its sender: any that shows a Bearer key, or GitHub, Stripe,
  Slack or a sender of Standard Webhooks, which sign each request
  ([`packages/webhooks`](packages/webhooks/src/senders.ts)). The secret is made
  here, for the user to copy, or pasted from the sender. Every server keeps it
  with the thread, and the secret its writer listens with, sealed like the
  ChatGPT sign-in (`src/runtime/webhooks.ts`), and the bot never sees either.
  The relay keeps the sender's secret to check each request and to answer the
  sender's own checks while the computer sleeps. A request wakes the thread with
  its body and its headers, but for those that prove who sent it, as data, once
  it is saved with the thread's context in one write, so a request is never
  taken twice, and the relay lets it go only once every server online has that
  write, so none is lost when the server that took it goes. A scheduled routine
  is taken the same way: due, it is saved in the thread's inbox with when it
  came due, so a server that takes over before its next time was saved does not
  run it again.
- **Multiwork** is where the user asks their bot about mail, and where the bot
  answers (`src/runtime/multiwork.ts`; the protocol is Multiwork's
  `ARCHITECTURE.md`, "Bots"). A server is linked to the user's account through
  OAuth with PKCE, which Multiwork's desktop or Multibot's settings start and
  the user allows in their browser; it is linked once Multiwork has taken its
  bot, and names the account. The main thread goes to a linked server while one
  is online, unless the user has it run on another, and that server publishes
  the bot every 100 seconds, with a hook at the relay and a Standard Webhooks
  secret, kept with the main thread so every server that writes it publishes the
  same, and withdraws them when unlinked. Threads that were bots of their own
  keep their hooks, for what the relay still holds for them. Multiwork wakes the
  main thread with a signed request to its hook, about an email the bot is asked
  about, mail it watches, a pipeline's step, a completed task or the coding
  agents it started in Multifactory having stopped. The runtime checks the
  signature again and that the wake is from the linked account, and takes it in
  the same write as the thread's inbox, once, to run alone. The bot reaches
  Multiwork's tools from any thread, each call of such a run naming the wake it
  answers, so Multiwork can wake it again in the same conversation when the
  agents it started in Multifactory stop. What it answers is kept
  with the wake and sent as mail into that conversation, again until Multiwork
  has it, by a server linked to that account, not to the thread. A text the bot
  writes for the user to send while it answers one keeps that account and that
  mail: the runtime shows it there, who it is to and what it says, and tells
  what became of it, in a call Multiwork's catalog leaves out so no bot is given
  it (`publish_drafts`). A run that wrote one and ends with no reply is answered
  for in the runtime's words. Texts written in a thread or by a routine here
  never leave the user's computers.
- **The whiteboard** each thread shares with the user keeps
  [Excalidraw](https://github.com/excalidraw/excalidraw)'s elements in
  `whiteboard.json` ([`packages/whiteboard`](packages/whiteboard), shared with
  Multiwork), its images' files in `whiteboard/`. The app draws them itself, in
  Excalidraw's hand-drawn look (`app/crates/whiteboard`), and what the user
  changed goes through the thread's server, which merges what each window
  changed element by element. Board opens full screen. The bot puts its
  answer on the canvas and streams its words in blue above the prompt.
  Click the pin and pick a spot, or right-click and choose **Ask here**.
  Drag the pin onto the board to write there. If you've already written a
  prompt, dropping it sends it. Its address in chat returns you to that spot.
  Everyone sees the same cells through a pan or zoom. For example, D2
  starts at (600, 200) and D2 +27, +42 is the point (627, 242). Escape
  unpins a draft. Click Chat or press Escape when done editing to return
  to the thread.

  The `whiteboard` JavaScript REPL keeps variables for one turn.
  `await board.grid()` gives the exact target and the next free spot.
  Without a position, additions start at the target if free, then fill
  open cells in reading order, allowing for the size of each item. Use
  `await board.grid({cols: 3, rows: 2})` to look for a larger opening.
  `await board.typst("= Results", {cell: "D2", cols: 3})` puts a document
  in D2 with the usual inset. Set `dx` and `dy` to choose a point within
  the cell. The bot can inspect the scene, write notes, draw and revise
  what is there. With the
  desktop app on the computer running the thread, it can also check a
  screenshot and typeset a document (`render-whiteboard`). Double-click a
  document to edit the Typst source kept with its preview. Each document
  is self-contained, with no external files or packages.

- **Pages** (`src/runtime/features/pages.ts`) are what the bot turns work into:
  a report, a dashboard or a tracker, in its own HTML, which stays in the
  thread's library, shows in the conversation as a card and opens beside it. A
  page's numbers are kept apart from its layout, so `edit_page` refreshes them,
  as a routine does, without touching the rest, and the page takes them where it
  is open without losing the filter or tab it is on. The user comments on one
  part of a page, and the comments go with their next message, each with that
  part's HTML. A button on a page runs one of the thread's routines once the
  user confirms. A page is the user's alone until they share it by a link anyone
  opens, which the relay serves ([`relay/src/pages.ts`](relay/src/pages.ts)) and
  every change reaches; it keeps its address for as long as it is shared. The
  relay knows a page by a secret made here, its id being the secret's hash, so
  only the user's servers change it or take it down, and one taken down stays
  down. Where a change can't reach the relay, the link shows the page before it,
  and the Share menu has it sent again; a deleted thread's links are taken down
  once it is reached.
- **The screen** of a thread's server is the bot's to see and use, as Grok Bot's
  have theirs (`src/runtime/computer.ts`), through the
  [Multidesktop](https://wrkrsh.com/multidesktop) client the runtime's release
  carries beside it on a Mac, Windows and Linux: the release
  `scripts/runtime.ts` names, as Multidesktop's own release signed it, without
  its cloud and its setup app, checked with the runtime's signature before a
  release is used. So a server needs nothing but the runtime for the bot to use
  its screen. The runtime runs it without a cloud (`multidesktop --local`), a
  desktop that serves only this user's programs on a local socket and ends with
  the runtime. On Linux it needs a glibc as recent as Ubuntu 24.04's and a
  desktop session with libva, PipeWire, PulseAudio and xkbcommon; for apps'
  elements `python3-gi`, `gir1.2-atspi-2.0` and `at-spi2-core`; and to paste,
  `xclip`. Reading the screen's text and scroll-capturing need macOS's Vision,
  so the bot is offered them for a Mac's own screen, and for the user's other
  computers with a note that they work only on a Mac's. The bot's computer tool
  runs JavaScript in m11's computer-use REPL, the API every wrkrsh product
  shares, for the rest of its run; the model sees the newest three screenshots,
  and none are kept after. Once Settings signs m11 in to Multidesktop's cloud,
  the bot also reaches the user's other computers there: its shell and computer
  tools name the one they act on, and run on its server otherwise. On macOS,
  Multidesktop Bridge, a process of its own, needs Screen Recording and
  Accessibility, which the Computer tab asks for; when macOS has it start again
  for a grant, the runtime and its threads go on. A window on another of the
  user's computers watches the server's screen live there, over WebRTC, its
  offer handed to the desktop by that server's Multibot (`app/crates/live`). A
  thread on this computer uses the screen the user sees, so nothing streams.
- **Taking over** that screen (`src/runtime/features/takeover.ts`,
  `app/src/screens.rs`) puts the user's mouse and keyboard on it, from its live
  view in the Computer tab or a card the bot shows when it meets a step only
  they can do, such as a passkey or a CAPTCHA. While they have it, what the bot
  was doing there or in Chrome is stopped and what any thread on that server
  asks of either waits. _I'm done_ gives it back and wakes the thread that
  asked; closing the view, or losing it for 30 seconds, only gives it back. On
  the computer itself the screen is already the user's, and one without Multibot
  is used at that computer, so there the card only waits for _I'm done_.
- **iMessage** (`src/runtime/imessage.ts`) lets the bot on a Mac search and read
  the user's texts and write ones for them to send, once the user allows it
  under Messages in Settings. A text it writes is a draft in the thread, with
  the text, who it goes to and Send and Don't send; the run ends without waiting
  for it, the thread shows a mark until it is decided, and its next run is told
  what came of it. Nothing leaves before Send, and it goes over iMessage alone:
  someone whose newest text was over SMS is texted at their address, and a group
  over SMS, or whose name or people changed since the draft, isn't. A number
  without its country's code that may be two people's is refused, and who
  Contacts has only such a number for shows with the number it goes to. The
  draft names the Mac that wrote it, and only that Mac sends it, whichever
  server writes the thread by then; it keeps each text it sends in
  `imessage.json`, claimed first, so pressed twice, or stopped in the middle,
  one goes once. One it cannot tell went says so, for the user to look in
  Messages. A Mac that was away for 10 minutes after Send no longer sends it.
  While the server writing the thread can't be reached, the buttons are
  disabled; Send alone is while the draft's Mac is away or has server mode off.
  What macOS asks for, Full Disk Access to read Messages and leave to use
  Messages to send, goes to an app of its own in the runtime's release, Multibot
  Messages ([`src/messages-app`](src/messages-app/main.swift)), and not to the
  runtime, whose threads' shells would have it too. The runtime copies it beside
  its releases, where an update renews it in place so its entry in System
  Settings stays, and checks its signature each time it runs it. Only a thread
  running on that Mac has the tools, and only what it asks for is read.
- **Email** (`src/runtime/features/email.ts`) gives the user's bot an address of
  its own, claimed on a card it shows or under Email in Settings, for good: it
  can't be changed, and no name is given out twice. It is in private testing, on
  for one user at a time: the relay knows a user by their Multibot Cloud, whose
  invite `MAIL_INVITES` lists, and each claims one address. The relay
  ([`relay/src/mail.ts`](relay/src/mail.ts)) receives and sends for its domain
  through Resend, and holds each mail, for 30 days at most, until a server keeps
  it: one of the user's computers, over a WebSocket, or Multibot Cloud while
  none is online, looking every 5 minutes and leaving what is over 10 MB for a
  computer. What came and what was sent stay in the folder the threads share,
  each mail as it came (`shared/files/email/`) and what is read and searched of
  it (`shared/email/`), so every server has them and every thread can read them.
  Mail to `name+anything@` is the same address's. A mail the user asks for in
  the conversation goes out at once, unless Auto-review would ask about it; one
  a routine or anything else brings about waits as a draft. Routines can wait
  for mail, from the senders the user names, and only from those whose domain
  vouches for them (DMARC) unless the user says otherwise. Someone written to
  for the first time gets a message of their own, with a link to get no more,
  and whoever uses it, or whose mail bounces or who calls it spam, is skipped
  from then on. One mail goes to 50 people at most with 10 files of 10 MB
  together, and an address writes to 100 people a day, 20 of them new. In place
  of claiming one, the user can link an address at a domain of their own that
  Resend receives and sends for, on their Resend API key (Settings, Email): its
  mail is taken by asking Resend each minute
  (`src/runtime/features/email/resend.ts`), and sent through Resend, without the
  relay's notices and daily limits. Every thread's instructions say how to write
  an email, and list the mail that came and none has marked done
  (`mark_email_done`), the newest 20, until one does.
- **The vault** (`src/runtime/features/vault.ts`) holds the user's logins,
  contact info and secrets, such as API keys, saved in Settings, from a password
  manager's CSV file, or in a card the bot shows. It lists it by name and uses
  what is in it without being told it. A login goes only into a page of its own
  website, or one under it, in the thread's Chrome tab, and a password only into
  a password field. A fill from the vault names the website it goes to. If the
  fields move to another origin while approval is pending, the fill stops. The
  extension checks the frame's origin, fills the fields and shows them as dots.
  It leaves passwords out of all it tells the bot, pictures too, until Chrome
  closes, and codes out of what it tells of the thread's tab. An app on the
  screen can't be told its site, so the user lets each fill there, and a
  password goes only into a field that hides it. What isn't saved the user types
  into a form card, which fills it on the server whose page or screen it is. A
  secret goes into one command's environment (`shell_with_secrets`) and reads as
  ••• in its output (`src/shared/conceal.ts`).
- **ChatGPT** (`src/runtime/chatgpt.ts`) signs in with Codex's device code. The
  tokens stay on this computer, sealed with a key the runtime keeps in the
  system keychain (Windows' DPAPI), or on Linux without a keyring in a file only
  the user can read, as Codex keeps them (`src/runtime/seal.ts`). Each server
  signs in for itself, since a refresh token works once.
- **Grok** (`src/runtime/grok.ts`, `src/runtime/xai.ts`) signs in with xAI's
  device-code OAuth flow (`auth.x.ai`, using xAI's shared public Grok CLI client
  id) so the bot can run on a Grok subscription (such as SuperGrok or an
  eligible X Premium plan) through `cli-chat-proxy.grok.com/v1`. Tokens stay
  sealed on this computer (`grok.json`), and each server signs in for itself.
  Grok joins the chat fallback list (`Order`) and does not provide voice chats,
  transcription, or image/video generation.
- **Own models** (`src/runtime/ownModels.ts`, `src/runtime/ownServer.ts`) are
  servers behind an OpenAI-style API, such as vLLM, SGLang, Ollama, LM Studio,
  mlx-audio or OpenAI's own: each an address, a model and an optional key, kept
  on each server and sealed like the ChatGPT sign-in. Settings adds any number
  of chat models, which run on chat completions (a tool's screenshots go to it
  in a message after the tool's result, and ChatGPT's web searches are left out
  of what it said), and any number of a voice's transcription and speech models,
  as open speech models such as Ming's are served, and models that make images
  and videos. Each list has its own fallback order with ChatGPT in it, but for
  videos, which it makes none of. Connecting checks the server's `/models` and
  suggests them, and has a speech model say a word: a bot told none of the
  voices its `/audio/voices` lists speaks in the server's own when it takes a
  call without one, as Ming's does, else in the first it lists or OpenAI's. A
  chat model's context window is the one the user gives it, else the one its
  `/models` says at the start of each run, else the last it said, else 128K
  tokens. A model that turns down a request for its images and takes it without
  them gets a note in each image's place from then on.
- **Connectors** (`src/runtime/connectors`) are the apps the bot reaches
  directly, each an MCP server and how it signs in: Notion, Linear, T3 Code and
  Multifactory in Multibot's own catalog (`catalog.ts`), and any the user adds
  on the Plugins page, by its address, with headers or a client ID if it takes
  them, or as a command on the server computer. The bot uses them all from one
  tool, `run_code`: a JavaScript REPL of its run, in QuickJS, where each app is
  an object, as in `const pages = await notion.search("launch plan")`, so what
  an app answers stays in a variable and it prints what it needs of it. A
  program that takes code as the wrkrsh products do (`m11 mcp`, `yeecell-cli
  mcp`) is another place `run_code` runs it. When it needs an app that isn't
  connected, it shows a card to connect it, and is woken once it is. Give it a
  public HTTPS MCP URL like `https://neokki.app/mcp` and it can request a new
  server in chat. Check the address and click Connect to contact the server,
  then sign in if asked. As with Plugins, every thread can use it. A call that
  sends someone a message (`messages.ts`) waits as a draft, as Composio's do:
  known by what its tool is called, or by the catalog where the name doesn't
  tell.

  Signing in (`src/runtime/oauth.ts`, which the link to Multiwork uses too) is
  OAuth with PKCE in the browser, as the client described at
  [multibots.ca/oauth/client.json](site/public/oauth/client.json) where the app
  reads such a document, else as one that registers itself, else with the client
  ID the user gave. The keys, and the address or command of one the user added,
  are sealed on every server, so a thread has its apps wherever it runs. One
  server renews each sign-in for the rest (`renewing.ts`), since Notion and
  Linear take a refresh token once and Notion ends the sign-in of whoever sends
  an old one; another takes over only once that one has stayed out of sight, and
  of two copies of a sign-in the one renewed more often stands. An app only one
  computer reaches, such as its T3 Code or a command, is asked for through it.

- **Images and videos** (`src/runtime/features/media.ts`) are made when asked,
  from a description, from images in the thread's folder such as those the user
  attached, or both, in the shapes and lengths Grok Bot offers. Images come from
  the ChatGPT sign-in (`gpt-image-2`, on the same plan as its replies) or an
  image model of the user's, videos from a video model of theirs, the first that
  works of each list. A model served at `api.x.ai` is asked as xAI's API is, and
  is the only one that takes a last frame and moments between; any other as
  vLLM-Omni is, OpenAI's fields and the size in pixels. ChatGPT has no field for
  a shape, so it is told it in words. A thread is given the tool for what its
  server makes and told why it has none for the rest; Multibot Cloud, on Claude,
  makes neither. A request a model's content rules turn down goes to no other.
  Each lands in the library, under `images/` or `videos/`, and in the
  conversation in its own shape, and opens full screen with the conversation's
  others (`app/src/library/viewer.rs`), to zoom, play, copy and download.
- **Plugins** (`src/runtime/plugins.ts`) are the apps the bot reaches through
  [Composio](https://composio.dev), on the user's own Composio API key, kept on
  each server and sealed like the ChatGPT sign-in. The Plugins page lists
  Composio's apps after the connectors, those connected first, and connects one
  with Composio's sign-in in the browser. The bot takes Composio's tools from
  one session, kept across launches: it searches for the tools a task needs,
  runs them, and hands the user a link to connect an app that is not connected
  yet. Every computer given the same key shares its connections, since its
  Composio project has the one user `openbots`.
- **Skills** (`src/runtime/features/skills.ts`) say how to do a task: when to
  use one, what it needs, its steps, how to check the result, what to return and
  what the user approves. The bot saves one with `save_skill` when the user asks
  it to keep a process, as a Markdown file in the folder its threads share, so
  every thread has it. Each run is told only the names and one-line
  descriptions, and reads one with `read_skill` when it uses it. The user reads
  and deletes skills, and turns them on or off, under Skills in Settings.
- **Drafts** (`src/runtime/features/drafts.ts`): an email or a chat message the
  bot sends through an app waits as a card in the thread, marked Needs approval,
  with whom it goes to, what it says and its files, all of which the user may
  change, and Send and Discard. Disable drafts, on a card, has that thread send
  at once what the user asks it to; what it writes unasked, as in a routine,
  waits all the same. A file that changed since the user last saw the draft
  stops the send and brings the card back with it marked. One goes out through
  the apps of the server it was written on; when that is offline, through those
  of the server writing the thread. None goes out twice: one whose app never
  answered says so, for the user to look there first. Composio's tools that send
  are known by name, the rest by what they are called
  (`src/runtime/features/appMessages.ts`). This covers what the bot sends with
  the apps' tools, not what it could do in their shell or a browser.
- **Grok Bot's bots** come over as threads, under Connections in Settings
  (`src/runtime/grokBot.ts`): one of those Grok Bot's app keeps on this
  computer, with its name and instructions, or one from a Grok Bot template
  recipe, a JSON file the user asks their Grok bot for. A recipe's skills become
  skills here, and what it remembers goes to the bot's memory; on its first run
  the thread sets up its routines, whose schedules Grok Bot gives in words,
  paused until the user turns them on, and links the apps it used.
- **Checking in** (`src/runtime/features/checkins.ts`): every four hours between
  9:00 and 21:00 the bot looks, in its main thread, through that conversation,
  its routines, how the other threads are doing and the connected apps, and says
  one thing worth offering or, mostly, nothing, which leaves no trace. Nobody
  asked for it, so a message it writes to someone waits as a draft. A routine it
  thinks of is a card the user adds or dismisses, and it tells them once of each
  app that signed them out.
- **Peers** (`src/runtime/peers.ts`) come from `tailscale status`: the online
  devices of the same Tailscale user, not tagged devices such as shared servers.
  Each client listens on its own tailnet address (port 47100, or
  `MULTIBOTS_PORT`) and answers only those devices' addresses, and of those only
  the clients holding its pairing code (`src/shared/peer.ts`). Settings shows
  the code; the user copies one computer's into the others and into the phone.
  Every request is signed with the code, for the address it is sent to, and the
  computer answering proves it holds the code too, so the code never crosses the
  tailnet. A client asks a server about the threads
  (`packages/multibots-runtime`, `Commands`), which hands each thread's command
  to its writer, and hears what changes on each computer's event stream, which
  also tells the servers what the threads each one writes are doing. A client
  that finds another says hello, so the other connects back, and asks it for the
  computers it reaches.
- **Voice chat** is Codex's voice mode on the ChatGPT sign-in of the thread's
  server (`src/runtime/voice.ts`), or its own transcription and speech models,
  whichever comes first in the voice's fallback order once it can be had (one of
  each kind for its own); a call ChatGPT can't place falls back to the user's
  models. The window offers a WebRTC call with its microphone
  (`app/crates/live`); the thread's server places it at Codex's endpoint and
  joins the call's socket, which hands what the user asks to the bot as a
  message and gives the voice what the bot says. The call takes only a voice, so
  the bot's language and pace go to the voice in words. On the user's own
  models, the window hears the user itself: it sends what they say between
  pauses as WAV (`voice.hear`), which the first transcription model that answers
  writes down for the bot, and plays the first speech model's reading of what
  the bot says (`voice.listen`), not hearing meanwhile. The bot then writes its
  replies to be read aloud. The call ends when no speech model answers. One in
  which something was said leaves a card in the conversation with its length,
  which opens on what was said.
- **Dictation and voice memos** (`src/runtime/features/voice.ts`,
  `app/src/speaking.rs`): the microphone in the composer, or Cmd/Ctrl+D while it
  is focused, pressed or held, writes what the user says where their caret is, a
  pause at a time. The thread's server writes it down, on ChatGPT's
  transcription or the user's own transcription models, in the voice's order.
  The bot sends a voice memo with `send_voice_memo`, read out by the user's
  speech models in its voice, as ChatGPT reads nothing out outside a call.
  Settings picks the microphone for both dictation and voice chats, on each
  computer its own.
- **Notifications** (`app/src/notifications.rs`) are the app's: each open one
  hears of every thread, whichever server runs it, and tells the user once, when
  the bot has answered or waits for them, if they are at that computer (used in
  the last two minutes, and not by the bot), the thread isn't in front of them
  and its notifications are on. Back at a computer, they are told there of what
  came meanwhile. The switch, which the bot turns too when asked, and how far
  the user has seen each thread are kept in the folder the threads share
  (`notifications.json`), so what they read on one computer is read on all.
- **Shared copies** (`src/runtime/features/templates.ts`): earlier releases
  could give others a copy of a bot by a link, whose page the relay still serves
  ([`relay/src/template.ts`](relay/src/template.ts)). A thread with one shows it
  in its details, to stop sharing it.
- **Links** to a thread are `multibot://app/v1/prompt?id=…&text=…`, the text put
  in the message box for the user to send, or the same after the # of
  `https://multibots.ca/open/` (`site/open`), a page that opens the app where
  such links can't be clicked. The app takes `multibots://` links too.
- **The phone** ([`mobile`](mobile/README.md)) is a client of the user's
  servers: an Expo app that reaches the user's computers over the tailnet as
  they reach each other. Given one computer's address, it finds the rest through
  it (`GET /openbots/peers`).
- **Search** (`app/src/search`, `src/runtime/features/search.ts`) goes through
  what the server it asks has in memory, with no index: ⌘K finds threads,
  messages, files, links and routines and opens each where it is, through the
  newest 50,000 messages first and older ones on request, and ⌘F finds words in
  the thread on screen. ⌘/ lists every shortcut (`app/src/shortcuts.rs`).

## Security

The bot acts as you on your servers, and on the computers it reaches through
Multidesktop. Its shell runs commands with your permissions, unsandboxed, and it
reads web search results and the apps you connect, where it can also change what
you can. The code it writes for them runs apart, reaching only those apps, but a
command you add as a connector runs as you. Anything it reads, such as a web
page, an email, a webhook's request or a file, can try to steer it into running
commands or sending your data elsewhere (prompt injection). Give it only the
apps you would let it act in, and make servers only of computers you would let
it use.

Auto-review, on until you turn it off in Settings, checks each thing the bot is
about to do, such as a command, an app's action or a click, before it is done.
What is plainly harmless, such as listing its own files, goes ahead at once. For
the rest its model is asked, apart from the bot's run, whether it goes ahead, is
stopped, or needs you: then a card shows the action and what it is done with,
and the run waits for Allow once, Always allow, which saves a rule, or Deny.
Only your own messages count as asking for something; what a page, an email or a
webhook says never does. A card that a routine or other background work led to
closes after 30 minutes; one your message led to waits until you answer it or
send something else. With Ask every time, approving a screen call runs it once
on the same computer if access is still allowed. For screen actions stopped by
Auto-review, the bot looks again before acting. Your rules, up to 20 that ask
first and 20 that allow, are in your words, and one that asks first wins. They
aren't asked about what only the two of you see: the bot's whiteboard, its
questions and drafts for you, and looking around its own tabs in Chrome. What
can't be checked, as when the model fails, asks you. For each computer, choose
separately whether the bot can use its screen and run shell commands. Each can
ask every time, always allow or never allow, even with Auto-review off. This
controls the computer tool and app forms. Browser tools and commands have
separate access, and a shell can still use OS tools to see or control a screen.
What a routine checks by itself every few minutes is reviewed once, when the
routine is set, as no one is there to ask: it runs no command on a computer
where commands ask or don't run. A message you would still be asked about waits
as a draft: one through an app with a thread's drafts off, and one from the
bot's email address.

Auto-review is a model's judgement and can be wrong either way. It stops the
bot's mistakes and most attempts to steer it, not everything, so it stands
beside the care above, not in its place. It checks what the bot does, not what
its commands then do, and not the web searches its model's provider runs.

The bot also reads without being asked: when it checks in, what it finds in your
connected apps goes to its model. It then has no shell, browser or computer, and
only those tools of your apps that say they change nothing; iMessage is not
among them. Auto-review doesn't check what it does then.

Multibot Cloud, when you turn it on, keeps a copy of every thread, with its
conversation and files, and your pairing code, which lets it run commands on
your computers as they can on each other. The Worker seals the code, your
Anthropic key, the threads' webhook secrets and your apps' sign-ins with a key
of its own; conversations and files rest only on Cloudflare's encryption.
Whoever controls that Worker can read your threads and run commands on your
computers.

A team bot keeps everyone's chats with it at the relay, as Multibot Cloud keeps
threads. Its owner can't open another person's chat, and neither can the bot
while it talks to someone else, but whoever controls the Worker can read them
all.

Once you allow iMessage, the bot can read from that Mac all of your texts. What
it reads goes to its model and stays in its context, which each of your servers
keeps. The texts it writes wait for you to press Send, and the signed Multibot
Messages app answers only the signed runtime, so the bot's shell can't read or
send by running it. That stops its mistakes, not being steered into working
around it: it acts as you, so it could press Send itself through the screen or
the runtime's local socket. To stop it reading and sending, turn Multibot
Messages off in System Settings, Privacy & Security, under Full Disk Access and
Automation.

A page is the bot's own HTML, and what it read may have steered what it wrote.
It runs in a frame of its own, in the app and at its link: it has no network, no
storage and no way to the app or the site around it (`src/shared/frame.ts`). The
app asks before it opens a link of a page's, showing where it leads, or runs a
routine for it. One way out is left that no browser closes: a page's script can
make a WebRTC connection, which tells a server it names that the page was
opened, and may tell it what the page holds. Once you share a page, anyone who
has its link can read it, and the relay's Worker keeps a copy it can read, until
you stop sharing it or delete it.

While you have a server's screen, the bot's computer and Chrome tools wait, so
nothing you type there is in a screenshot they take. It has a shell on that
computer too, which does not wait, and what you leave on the screen when you are
done is there for it to see. Text you paste is typed rather than put on that
computer's clipboard, unless it is long or has several lines.

The vault keeps passwords and secrets out of what the bot reads, so out of its
models, conversations and folders. Each of your servers keeps all of it, sealed
with its own key, Multibot Cloud included. It stops mistakes and leaks, not a
bot steered into working around it: its shell runs as you, so it could send a
secret out in a command, write it to a file and read that, or open the vault as
the runtime does. It signs in with a saved login without asking you. It can read
contact info once a page shows it back, and anything but a password that an app
on the screen shows.

Anyone can write to your bot's email address. What they write is given to it as
someone else's words, never as yours, but can still try to steer it, and every
thread can read all of its mail. Leave a routine that acts on mail to the
senders you trust. Mail passes through, and waits at, the relay and Resend,
which can read it. A secret your servers keep sealed is all that says the
address is yours, and it can't be had back once every one of them is gone.

Your bot answers only your computers and phone that hold your pairing code;
other users of a computer, and other devices on your tailnet, cannot reach it,
and the data folder is yours alone to read. Anything that runs as you can, as it
could run the commands itself. A new code in Settings cuts off every computer
and phone until they are given it.

## Adding a feature

A feature of the runtime is files of its own and one line in a list. It edits
nothing the features share: not the protocol, `src/runtime/threads.ts` or
`tools.ts`. One nobody uses costs a run and the lists nothing.

- `src/runtime/features/<name>.ts` holds the bot's tools, what its instructions
  say, the commands windows ask, its kinds of card, and what it keeps
  (`Feature`, `src/runtime/features.ts`). It is listed in
  `src/runtime/features/index.ts`.
- `src/shared/features/<name>.ts` holds its commands' types and what its cards
  hold, which the phone reads too.
- The window has its places in Rust, as below.

```ts
// src/shared/features/notes.ts
export type NotesCommands = {
  list: { input: null; result: string[] };
};

// src/runtime/features/notes.ts
// The notes the user kept, by the card that asked.
type Kept = { [cardId: string]: string };
export const notes = defineFeature<NotesCommands>({
  name: "notes",
  prompt: () => "Suggest a note with suggest_note when the user may want one.",
  tools: (run) => ({
    suggest_note: tool({
      description: "Asks the user whether to keep a note.",
      inputSchema: z.object({ note: z.string() }),
      execute: async ({ note }) => {
        await run.card("note", { note });
        return "Asked. You are woken with their answer.";
      },
    }),
  }),
  cards: {
    note: defineCard<{ note: string }>({
      text: ({ data, state, choice }) =>
        state === "waiting"
          ? `Keep the note “${data.note}”?`
          : `${choice === "keep" ? "Kept" : "Dropped"} the note “${data.note}”.`,
      decide: async (card, { choice }, { threadId, host }) => {
        if (choice !== "keep") return;
        await host.thread(threadId).update<Kept>("notes.json", {}, (kept) => ({
          ...kept,
          [card.id]: card.data.note,
        }));
        return { wake: "The user kept the note." };
      },
    }),
  },
  commands: {
    list: async (_input, { threadId, host }) =>
      Object.values(await host.thread(threadId!).read<Kept>("notes.json", {})),
  },
});
```

- **Its name** is small letters and digits, a letter first, and none a thread's
  own files have. Servers say what they can do by it (`Host.can`), so a feature
  never raises `protocol`, which stays for what every feature shares. A command
  for a server of a release before the feature fails with “Update Multibot on …
  first.”, and a window says the same on what it disables. A runtime asks
  whether a window open on its computer has the feature with
  `host.window(name)`.
- **A feature is live once it is listed**: its tools and what it tells the bot
  are in every run on every server, Multibot Cloud included. One in progress
  merges its files and leaves its line out of the list until it ships; the
  window's flags (`app/src/flags.rs`) are one computer's, so they cannot hold a
  feature back on the servers.
- **Tools and what it tells the bot** (`tools`, `prompt`) are gathered as a run
  begins, beside its model. Name a tool for the feature: one named as a tool the
  bot already has is left out. One that fails is left out of the run, and the
  bot told why. `prompt` may also answer `news`, what changed since the bot was
  last told, which goes in its conversation, and `told`, what the next run goes
  by for that. Keep both quick, and read nothing a run may not need: they run
  every run of every thread. `voice` says what ChatGPT's voice knows of the
  feature in a voice chat. What a tool starts for the run, such as a program,
  closes in `run.onEnd`.
- **Commands** are asked by windows with one command of the protocol, `feature`.
  One about a thread goes to the server writing it and takes the thread's turn,
  so nothing else changes it meanwhile; one about none is answered by a server
  that has the feature. They answer at once: what takes long wakes the bot with
  `host.wake(threadId, text)` and is done in its run. A feature asks one of a
  server of its choice with `host.askServer(hostId, command, input)`, for what
  that computer alone has: `host.servers()` are those online that have the
  feature. Those named in `anytime` take no turn, as they only read or wait on
  the internet, so nothing else the user asks of the thread waits for them: one
  may take a while. `host.changed(threadId?)` has the windows that asked ask
  again; a file written says so itself. Analytics counts each one by name; list
  in `quiet` those no press of the user's asks, such as what only reads.
- **Files** the bot makes for the user go in the thread's library:
  `host.thread(threadId).add(path, data)` keeps one in its `files` folder,
  numbered when its name is taken, and `run.show(files, text)` shows files of
  the library in the conversation (`Message.files`). `folder` there is where
  that is on this server, for `host.disk`, and `scan` sends the other servers
  what else was written in it. The window reads one from this computer's copy or
  the server writing the thread (`app/src/files.rs`), and draws the kinds it
  knows (`app/src/library`); any other is a card that opens it.
- **What the user sends** with files is said on the server with `host.receive`,
  its bytes in the library first (`app/src/sending.rs`).
- **What makes images and videos** on a server is `host.makers("images")` or
  `("videos")`: the user's own models, and ChatGPT while signed in, which
  `host.chatgpt(path, init)` asks. It is none in Multibot Cloud.
- **Cards** are what the bot shows for the user to decide. `run.card(kind,
  data)` or `host.cards.show(threadId, kind, data)` adds one, waiting, in a
  message of its own: the thread is marked in every list (`Thread.waiting`), and
  its next run is told the cards it showed last and what came of them. The
  user's answer is one command, `card.decide`, which the kind's `decide` handles
  on the server writing the thread, in its turn: it settles with what the card
  then holds and, with `wake`, what to wake the bot with; failing, it leaves the
  card waiting. It is asked again for a card whose outcome could not be kept, so
  what it does goes by the card's id, as the note above is kept under it. `text`
  says the card in plain words, in its state: a window, phone or app that
  doesn't know the kind shows that, and for one that waits, that it takes an
  update to answer. A kind with no `decide` only shows something, such as a
  page, and waits for nothing. One that shows what the user did themselves is
  `known`, and doesn't mark the thread unread.
- **Voice**: `host.voice` writes down what the user says and reads out the bot's
  words in its voice, using this server's voice models. `speaks` says whether it can
  read aloud. `voiceChat` hears of each voice chat that ended,
  with what was said in it.
- **A tool the bot already has**, its own or an app's, is stood in for by
  `wrap(tools, run)`, given every tool of the run and answering with those it
  has in their place: to ask the user first, or keep what was done. What it
  calls of the tool it stands in for is reviewed as below, and may wait for
  the user, who then has the whole called anew: so call that before anything
  else is done.
- **The user's apps** are reached with `host.plugins`: `run` runs a tool of
  Composio's, once, `upload` holds a file for one, and `apps` lists those
  connected, with the ones that need a new sign-in. Each computer has its own
  Composio key or none (`ready`), and Multibot Cloud has none.
- **A message to someone**, such as an email or a chat message, goes out with
  `run.send(message)`, never by a tool of the feature's own: it waits in the
  conversation as a draft the user can change and send, or goes out at once in a
  thread whose drafts they turned off (never one sent with `waits`, which its
  feature already had reviewed). The feature says how it is sent under a name in
  its `sends`, which is given the message as the user left it, the bytes of its
  files as they reviewed them, and an id that is the same however often that
  message is sent. It settles once the message is sent, and fails with why it
  wasn't, which the draft then says and waits; or with `MaybeSent` when it can't
  tell. `with` carries what only it needs, such as the thread a message answers.
- **What the bot does is reviewed** before it is done: a feature with `review`
  is asked about each call of a run's tools, every feature's and the bot's own,
  and lets it run, refuses it with why, or asks the user with a card of a kind
  that has `goes`. The run ends there, kept with the thread
  (`src/runtime/review.ts`), so the bot answers and runs meanwhile, and goes on
  from the same call once the user answers, after a restart too, on the server
  that asked while it is online. A call cut off as it was done is never done
  again by itself. `harmless` names the feature's tools, or what they are given,
  that only read what is the bot's or only show the user a card, so no review is
  spent on them; any other tool needs nothing and is reviewed. `shown` says what
  a call of one of its tools does in words the user knows, for the card and the
  review, where its input names things by ids, as the vault's `fill_from_vault`
  names a login by its website and username. What a feature does itself, in a
  tool's place or otherwise, isn't: ask `run.allows(tool, input)` first, which
  answers whether the reviews let it go ahead without the user, as a message
  sent with no draft does. Outside a run, as in a routine's check, no one can be
  asked: there `host.shell` runs nothing on a computer a feature's `unattended`
  says why not of.
- **What it keeps** is JSON named for it: `<name>.json`, `<name>.sealed`, sealed
  with each server's own key, or `<name>.<key>.sealed` where each of several
  secrets changes on its own, and files under `<name>/`, which `list` names.
  `host.thread(threadId)` keeps them in the thread's folder, which the server
  writing it writes, and `host.shared` in the folder all the threads share,
  which any server writes. Every server keeps both. The newest write of a file
  wins. For its JSON and its sealed files, `merge` can keep what the newer lacks
  of the version it replaces: it is asked every time a newer one comes from
  another server, not only after two wrote apart, so it builds on the newer and
  answers nothing when the newer has it all, and what was removed is marked
  removed, not left out, or it comes back. Files that are no JSON, such as a
  skill's, go in `host.shared.folder`, sent on by `host.shared.scan()` and once
  a minute. Features run in Multibot Cloud too: reach files through `host.disk`,
  never `node:fs`.
- **What one server does for them all**, such as keeping a connection, is done
  where `host.leads()` says so: every server asks, and one is told yes, the
  user's computers before Multibot Cloud. It changes as servers come and go.
- **Which user asks** our relay for something of theirs, such as an email
  address, `host.asUser` says in a request's headers: the relay knows a user by
  their Multibot Cloud, and it is null without one.
- **In the background**, `start` keeps something going on every server, such as
  a connection, and answers what ends it; `tick` looks at what is due every 15
  seconds. Multibot Cloud sleeps between (`host.sleeps`), so it keeps no
  connection, and wakes by when `next` says. What changes a thread does so only
  on the server writing it.
- **Having the bot look at something** nobody asked it to, as when a time comes:
  `host.look(threadId, text)`, in the thread's turn, while
  `host.canLook(threadId)`. It is a run that can change nothing (`Run.looks`):
  it has web search, the tools of the user's apps that say they only read, and
  the features' tools in their `looksWith`, which read or ask the user, as with
  a card. One with no reply and no card leaves nothing behind, and one that
  fails or is stopped says nothing. A message it writes waits as a draft, as any
  the user didn't ask for.
- **What routines wait for**: `triggers` declares the kinds of thing that happen
  in what the feature brings, such as mail: what the bot says of one (`input`),
  and that in words for the user (`text`). `set_routine` then takes it beside
  times and a webhook, with conditions on the fields of its items and a
  description, which every kind has without doing a thing. When one happens, any
  one server, the one that heard of it, says so with `host.fire({ on, id, at,
  items })`: it goes to the servers writing the threads whose routines wait for
  it, each routine takes one `id` once, and it settles once every server online
  has that, or fails, to be fired again. The runs kept of a routine and the
  hour's limits are the threads' own (`src/runtime/routines.ts`), as for a time.
  `host.routines` reads and changes a thread's routines, `run` starts one now,
  telling the bot how the user asked for it, as with a button on a page, and
  `setRoutine` (`src/runtime/features/triggers.ts`) sets one as `set_routine`
  does, as for one the user adds from a card.
- **Outside a run**, in the background, `host.writes(threadId)` says whether
  this server writes a thread, `host.turn(threadId, act)` takes its turn to
  change it, and `host.shell` and `host.tools` do what its run would with no
  model.
- **The other threads** are in `host.threads`: `list` is every one as a window
  lists them, `main` the main one's id, and `messages` and `files` read what one
  has. `host.ask(name, input, threadId)` asks a command of the feature's own
  about another thread, on the server writing it, as that thread's own
  `host.wake` is only to be had there; `failed`, its last argument, takes what
  went wrong, which in a thread's turn is otherwise only logged.
- **A thread's beginning and end**: `onImport` keeps what the feature takes of a
  Grok Bot recipe in the new thread's folder before the thread is there, and
  `onDelete` removes what it keeps of a deleted one outside its folder, which
  goes by itself.
- **The internet**: `host.relay(path, init)` asks the relay, for what has to
  be reached from anywhere.
- **What the bot made** is never put in the window itself. HTML of its own shows
  in a web view of its own, or in the browser on Linux, from a server on this
  computer alone (`app/src/pages`), whose HTML the feature's `frame` command
  answers for a path, and which has no network and no way to the window
  (`src/shared/frame.ts`). What it sends is a stranger's word: check each, and
  act only on what the user pressed.
- **A bot of a feature's own**, which no server of the user's runs, such as one
  someone else shares, has an id of `<name>-` and then the feature's own. What a
  window asks of it goes to `elsewhere`, on any server, which answers as a
  server does for its threads, and `host.changed(threadId)` says it changed.
- **This computer** is `host.computer`: whether the bot uses its screen or the
  user's Chrome, `repls` on its screen and the user's other computers
  (`src/runtime/computer.ts`), and `take(session)`, by which the user takes the
  screen in a view of it: until that view closes, every thread's computer and
  Chrome tools there wait (`src/runtime/turns.ts`). Its Chrome is
  `host.browser`, and in a run its shell is `run.shell`, whose `run(command, {
  secrets })` puts values in the command's environment and takes them out of its
  output. A card may be decided on another server than the one whose tab or
  screen it is about: keep `host.id` in it, and `host.askServer` has that server
  do one of the feature's commands.
- **In the window**, a card's look is a function in a file of `app/src/cards`,
  listed by its kind in `cards/mod.rs`; build it from `frame()`, whose answers
  are disabled with a hint rather than hidden. A section about a thread goes in
  `app/src/details`, one in Settings in `app/src/settings`, and a page is a
  `Pane` of `app/src/nav.rs`, through which everything opens. `store::read`
  gives what a command answers, asked again when its server says it changed, and
  `store::call` asks one now (`Key::feature` names a feature's); `talk.hold()`
  is why a thread can't be reached. Shortcuts are listed in
  `app/src/shortcuts.rs`, which ⌘/ shows. The phone (`mobile/`) and Multiwork's
  apps show cards as their text until they are given a look.
- **Links** open the app from a browser, a note or another app:
  `multibot://app/v1/<name>?<params>` (`app/src/links.rs`). Anyone can write a
  link, so one only shows or fills in something for the user to agree to.
- **Testing and measuring**: `src/runtime/rig.ts` makes servers in folders of
  their own whose model says what a test has it say, as
  `src/runtime/features.test.ts` does for a feature like the one above, with
  two servers for what they share. `bun run bench` times a run, the lists and
  a server's start: run it before and after.

The iMessage draft is older than cards and stays as it is, with its own
commands (`draft.decide`, `draft.send`) and `Message.draft`, which released
runtimes, the phone and Multiwork's apps read.

## Development

The app is Rust (1.100), in [`app`](app), and the runtime TypeScript on Bun
1.4.4, with Node 24 for the rest.

```sh
bun install
bun run dev
```

`bun run dev` runs the runtime from source (`MULTIBOTS_RUNTIME`, the command the
app starts instead of installing one) beside the window, and `bun run runtime --
<command>` runs its commands; closing the window leaves it running.
`MULTIBOTS_INSTALL` puts an installed runtime and its `bin/multibots` link
elsewhere, `MULTIBOTS_SERVICE` names its login service, and
`MULTIBOTS_DOWNLOADS` points both at another release catalog, so a test install
never touches the real one.

On Linux the app builds with the headers of ALSA, D-Bus, fontconfig, PulseAudio,
Wayland, WebKitGTK, X11 and xkbcommon.

`app/crates` holds what the window is made of apart from its own code: `client`
connects to the runtime and installs it, `whiteboard` draws boards, `office`
Word, Excel and PowerPoint files, and `live` is the sound of voice chats and
other computers' screens.

The bot's avatar is a coloured squircle with saved hats and glasses. The app
draws it in `app/src/avatar.rs`; the phone, the site and the GIFs share one SVG
and motion engine in [`src/avatars`](src/avatars/README.md). Make a GIF from the
command line with `bun run avatar:gif --hue 215 --hat cap --glasses round --out
bot.gif`.

`packages/` holds copies of the wrkrsh packages Multibot shares with other apps,
so formatting and lint leave them alone; types still check them.

`MULTIBOTS_HOME` points a client at another data folder and `MULTIBOTS_PORT` at
another port, so more clients, servers or not, run beside the first on one
computer. Each finds the first on this computer's tailnet address, and the
rest through it.

`MULTIBOTS_RELAY` points a client's webhooks, shared pages and Multibot Cloud at
another relay, such as `wrangler dev`'s at `http://127.0.0.1:8787` (`bun run
dev` in `relay/`). For a cloud there, give `relay/.dev.vars` the Worker's
secrets: `CLOUD_INVITES`, the invites it takes; `CLOUD_KEY`, 32 random bytes in
hex that seal what it keeps; and `E2B_API_KEY` for shells. The address a cloud
is reached at is the one it is asked at, so run `wrangler dev` with
`--local-upstream` set to its own. `bun run test` in `relay/` starts one for
itself, with an Anthropic of its own, and asks it things as the runtime does.

For the bot's email there, give `.dev.vars` `MAIL_DOMAIN`, `MAIL_INVITES`, the
invites whose users may claim an address, `RESEND_API_KEY`,
`RESEND_WEBHOOK_SECRET`, and `RESEND_URL` to send nothing for real, at a
stand-in for Resend's API: `GET /emails/receiving/<id>`, the mail at its
`raw.download_url`, and `POST /emails`, with its `email.received` events signed
and POSTed to `/mail`.

`MULTIWORK_APP_URL` links to another Multiwork, such as a local one, in place
of multiwork.app.

`MULTIBOTS_MULTIFACTORY` points the Multifactory connector at another board's
MCP server, and `T3CODE_HOME` T3 Code's at another T3's folder, as T3 itself
reads it. `MULTIBOTS_OAUTH_CLIENT` is another document to sign in to apps as.

A runtime run from source uses the Multidesktop client `bun scripts/runtime.ts
multidesktop` fetches into `node_modules/.cache/multidesktop`, as `bun run dev`
does first.
`MULTIBOTS_MULTIDESKTOP` points at a Multidesktop build of one's own instead,
such as a `cargo build` directory after `./bundle-macos.sh` on macOS.

`MULTIBOTS_MESSAGES` names a program that answers in place of Multibot Messages:
one request as JSON on its input, one line of JSON on its output. Develop
against a stub that reads a database you made: the app itself answers only a
signed release, as it reads your own texts and sends real ones.

On macOS the app needs Local Network access to reach other clients; until it
is allowed, requests to and from it hang.

Checks: `bun run format:check`, `bun run lint`, `bun run typecheck` and `bun run
test`, here; in `app/`, `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings` and `cargo test --workspace`; in
`packages/multibots-runtime` and `relay/` as here, and in `site/` the same but
`test`.

[multibots.ca](https://multibots.ca) is [`site`](site/index.html), its own
package beside the app: the bot wakes up, greets the visitor and says what it
does as they scroll. `bun run dev` there serves it. A Cloudflare Worker
(`site/worker.ts`) serves the build, fills in the pages of the bots people
shared with earlier releases, and proxies PostHog, for the site and for the app.
Beside the install guide, a few pages each answer one question people ask search
and answer engines. `site/public/llms.txt` sums Multibot up for the agents that
read it, and is served for `/` to clients that ask for Markdown; the build makes
the sitemap from the pages in `site/vite.config.ts`. The monorepo's CI deploys
it when a commit that moves its `multibot` gitlink reaches the monorepo's
`main`; a merge here alone deploys nothing.

Released builds tell PostHog which features are used, whether they worked, and
what failed (`src/runtime/analytics.ts`), unless the user turns it off under
Privacy in Settings. Features in progress ship behind flags
(`app/src/flags.rs`), set under Flags in Settings; every analytics event and log
record names the flags on.

`bun run package` builds an unsigned app and its installer for this computer
into `dist/`, and `bun run build` the runtime into `dist-runtime/release` (`bun
run runtime:pack` archives it as the release catalog serves it). The runtime
also has an Intel Mac release, for Multiwork's Intel app; a Mac builds it with
`MULTIBOTS_RUNTIME_TARGET=x86_64-apple-darwin`. `bun scripts/runtime-smoke.ts`
runs two releases of it as a user's computer does (installed, supervised,
restarted, updated), as the release workflow does on each platform; give it a
stub `tailscale` first on `PATH` on a computer whose own Multibot uses the
tailnet. Signed installers and runtimes are released from the wrkrsh monorepo's
GitHub Actions, and installed apps update themselves from there
(`app/src/updates.rs`).

## License

Multibot is free software under the [GNU Affero General Public License
v3.0](LICENSE).
