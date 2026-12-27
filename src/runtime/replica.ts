import { randomBytes } from "node:crypto";
import { constants } from "node:fs";
import { dirname, join, relative, sep } from "node:path";

import { sharedId } from "@wrkrsh/multibots-runtime";
import type { Disk } from "./disk";

// Every server keeps a copy of every thread's folder (`bots/<id>`), so the
// threads outlive any server. One server writes a thread at a time
// (src/runtime/threads.ts), and sends each file it changes to the other servers
// at once, with its version: when it was written, and by which server. A copy
// takes a file only when it is newer than the one it has. Every change to a
// thread's folder, written here or sent from elsewhere, is made after the one
// before it, so each is compared with, written and recorded as that one left
// it. Two servers that meet, as when one was away, each take what the other has
// newer, by their versions. A file removed, and a thread deleted, are kept as
// versions too, so a copy that was away does not bring them back. A thread's
// own sealed file travels as what it holds, sealed again by each server's own
// keychain. Only regular files travel: a link is taken for a file removed.

// When it was written, never before the version it replaced, and by which
// server; and for a thread's run state, its term: how many times a server was
// given the bot, which outranks the time, so a server that held the bot before
// cannot write over the one holding it now, however late it writes.
export type Version = [at: number, by: string, term?: number];
type Members = Record<string, Version>;
type Entry =
  | { v: Version; size: number; mtime: number; members?: Members }
  | { v: Version; gone: true };
// A thread's files, by their paths in its folder, with `/` between names.
type Manifest = Record<string, Entry>;
// What one server tells another it has: each thread's files' versions.
export type Manifests = Record<string, Record<string, Version>>;
// A file on its way to another server, base64, or null when removed.
export type Copy = {
  threadId: string;
  path: string;
  v: Version;
  members?: Members;
  data: string | null;
};

const newer = (a: Version, than: Version | undefined) => {
  if (!than) return true;
  const terms = (a[2] ?? 0) - (than[2] ?? 0);
  if (terms) return terms > 0;
  return a[0] > than[0] || (a[0] === than[0] && a[1] > than[1]);
};

// Routines and their sealed webhooks are each kept in one file. Keep the
// version of each id (even one removed) in the manifest and on the copy.
// This leaves the files readable by older servers and no secrets in the
// manifest. A copy from before this information keeps whole-file ordering.
const grouped = (path: string) =>
  path === "routines.json" || path === "webhooks.sealed";

const membersOf = (text: string): Map<string, unknown> => {
  const data = JSON.parse(text);
  return new Map(
    Array.isArray(data)
      ? data.map((row: { id: string }) => [row.id, row] as const)
      : Object.entries(data),
  );
};

const memberVersions = (
  previous: Entry | undefined,
  before: string | null,
  text: string,
  v: Version,
) => {
  const left = before ? membersOf(before) : new Map<string, unknown>();
  const right = membersOf(text);
  const versions = new Map(
    Object.entries(
      previous && !("gone" in previous) ? (previous.members ?? {}) : {},
    ),
  );
  for (const id of new Set([...left.keys(), ...right.keys()])) {
    const same = JSON.stringify(left.get(id)) === JSON.stringify(right.get(id));
    versions.set(id, same && previous ? (versions.get(id) ?? previous.v) : v);
  }
  return Object.fromEntries(versions);
};

const mergeMembers = (
  path: string,
  older: string,
  before: Members,
  incoming: string,
  after: Members,
) => {
  const here = membersOf(older);
  const there = membersOf(incoming);
  const versions = new Map(Object.entries(after));
  let changed = false;
  for (const [id, v] of Object.entries(before)) {
    const theirs = versions.get(id);
    // A removed routine cannot be edited back to life. A webhook can
    // deliberately be removed and added again to an existing routine.
    const removal =
      path === "routines.json" && theirs && here.has(id) !== there.has(id);
    if (removal ? here.has(id) : !newer(v, theirs)) continue;
    if (here.has(id)) there.set(id, here.get(id));
    else there.delete(id);
    versions.set(id, v);
    changed = true;
  }
  if (!changed) return null;
  return {
    members: Object.fromEntries(versions),
    text: JSON.stringify(
      path === "routines.json"
        ? [...there.values()]
        : Object.fromEntries(there),
    ),
  };
};

// A thread's library goes before its own files, which refer to it, so a server
// that has a step of a run has the files that step made.
const byFolder = (a: string, b: string) =>
  Number(b.includes("/")) - Number(a.includes("/"));

const versions = ".versions.json";
// What marks a deleted thread.
export const deleted = "deleted";
// The folders of a thread whose files change without a write here: its library,
// which its shell writes, and its whiteboard's images. Packages a shell
// installs are left out; they come again from where they came.
const scanned = ["files", "whiteboard"];
// Whether a file is in one of them, where a scan finds what changed; any
// other is written here (`write`) or comes from another server.
const scans = (path: string) =>
  scanned.some((dir) => path.startsWith(`${dir}/`));
const skipped = new Set(["node_modules"]);
// The largest file a computer takes; Multibot Cloud takes less, and says so
// (`HostInfo`). One larger than a server takes never goes there.
export const largestFile = 200 * 1024 * 1024;

// A thread's own sealed file, such as its webhooks' secrets; one in its library
// is the user's own file.
const sealed = (path: string) =>
  !path.includes("/") && path.endsWith(".sealed");

// A path in a thread's folder, every name in it a name.
const inFolder = (path: string) =>
  path !== versions &&
  path.split("/").every((name) => name && name !== "." && name !== "..");

type Info = { size: number; mtimeMs: number };

// A file or folder that is not there is null; failing to read one that is
// fails, so it is never taken for removed.
export const absent = (error: NodeJS.ErrnoException) => {
  if (error.code === "ENOENT") return null;
  throw error;
};

// Removes a folder that holds only folders, and what no copy keeps (links,
// left as such, and scratch), deepest first, one at a time, so one that
// holds a file, even one made meanwhile, fails it.
const removeFolders = async (disk: Disk, dir: string) => {
  for (const entry of await disk.entries(dir)) {
    const full = join(dir, entry.name);
    if (skipped.has(entry.name))
      await disk.rm(full, { force: true, recursive: true });
    else if (entry.isDirectory()) await removeFolders(disk, full);
    else if (entry.isSymbolicLink() || entry.name.endsWith(".tmp"))
      await disk.rm(full, { force: true });
  }
  await disk.rmdir(dir);
};

const sameVersion = (a: Version, b: Version) =>
  a[0] === b[0] && a[1] === b[1] && (a[2] ?? 0) === (b[2] ?? 0);

// Where a file that came for a path whose file here is too large to go is
// kept, beside it, named for the server it came from, and numbered after
// the first, so none is written over; its name cut short to fit the 255
// bytes file systems allow, with room for a write's ".tmp".
const beside = (path: string, by: string, copy = 1) => {
  const folder = path.slice(0, path.lastIndexOf("/") + 1);
  const name = path.slice(folder.length);
  const dot = name.lastIndexOf(".");
  let [stem, extension] =
    dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  const mark = ` (from ${by.slice(0, 8)}${copy > 1 ? ` ${copy}` : ""})`;
  const room = () => Buffer.byteLength(`${stem}${mark}${extension}.tmp`);
  while (room() > 255 && stem) stem = [...stem].slice(0, -1).join("");
  while (room() > 255 && extension)
    extension = [...extension].slice(0, -1).join("");
  return `${folder}${stem}${mark}${extension}`;
};

export class Replica {
  private readonly manifests = new Map<string, Manifest>();
  // Each server's copies, sent in order.
  private readonly queues = new Map<string, Promise<unknown>>();
  // Each thread's changes, made in order.
  private readonly changes = new Map<string, Promise<unknown>>();
  // The servers a copy failed to reach, by the threads whose copies they missed
  // ("*" for all, as for a server back online), handed what they missed later
  // and sent no copy of those threads until then; and the threads whose copies
  // skipped or failed them meanwhile.
  private readonly behind = new Map<string, Set<string>>();
  private readonly missed = new Map<string, Set<string>>();
  // The servers this one could not catch up with yet.
  private readonly uncaught = new Set<string>();
  private catchingUp = 0;
  // The retry under way, which a later one waits for rather than repeats,
  // and each server's handing of what it missed, one at a time.
  private retrying: Promise<void> | null = null;
  private readonly handing = new Map<string, Promise<void>>();
  // How many times each server came back online, so a handing begun
  // before does not decide what it now waits for.
  private readonly meetings = new Map<string, number>();
  // This computer let its copies go: nothing changes them any more.
  private cleared = false;
  // Aborted while copies are held back, as while the runtime stops: what
  // is going stops, and what would go is noted for the next handing.
  private sending = new AbortController();

  constructor(
    private readonly options: {
      disk: Disk;
      dir: string;
      hostId: string;
      // The other servers online, by id.
      servers: () => string[];
      // The largest file a server takes, this one included.
      largest: (hostId: string) => number;
      send: (hostId: string, copy: Copy, signal: AbortSignal) => Promise<void>;
      manifest: (hostId: string) => Promise<Manifests>;
      fetch: (
        hostId: string,
        threadId: string,
        path: string,
      ) => Promise<Copy | null>;
      // A file another server wrote is here now: the change settles once
      // what it says is taken in.
      onApplied: (threadId: string, path: string) => Promise<void>;
      // Catching up with another server failed, to be tried again.
      onBehind: (hostId: string, error: unknown) => void;
      // Two servers' versions of a file, each with what the other lacks,
      // as after servers that could not reach each other both wrote it:
      // what the two make together, or null when the newer has it all.
      merge: (path: string, older: string, newer: string) => string | null;
    },
  ) {}

  // Whether this server has caught up with every other server it met.
  caughtUp() {
    return this.uncaught.size === 0;
  }

  // Are copies still arriving in this pass? A failed pass can leave a
  // server behind for much longer than the actual transfer.
  receiving() {
    return this.catchingUp > 0;
  }

  // Sends no copies until `sendCopies`: what is going stops, and what
  // would go waits for the next handing, so what is written here no
  // longer waits on another server.
  holdCopies() {
    this.sending.abort();
  }

  sendCopies() {
    if (this.sending.signal.aborted) this.sending = new AbortController();
  }

  // Whether copies of a thread wait for a server to be handed what it missed.
  behindOn(hostId: string, threadId: string) {
    const threads = this.behind.get(hostId);
    return Boolean(threads && (threads.has("*") || threads.has(threadId)));
  }

  private note(
    noted: Map<string, Set<string>>,
    hostId: string,
    threadId: string,
  ) {
    noted.set(hostId, new Set(noted.get(hostId)).add(threadId));
  }

  private get disk() {
    return this.options.disk;
  }

  // The names in a folder, or null when it is not there.
  private async names(dir: string) {
    const entries = await this.disk.entries(dir).catch(absent);
    return entries?.map(({ name }) => name) ?? null;
  }

  // A file's bytes, not through a link put in its place.
  private readOwn(file: string) {
    return this.disk
      .readFile(file, {
        flag: constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0),
      })
      .catch(absent);
  }

  // What a sealed file here holds, or null when this server can't open it.
  private opened(threadId: string, path: string) {
    return this.disk.readSealed<unknown>(this.file(threadId, path)).then(
      (value) => JSON.stringify(value),
      () => null,
    );
  }

  private file(threadId: string, path = "") {
    return join(this.options.dir, threadId, ...path.split("/"));
  }

  async load() {
    this.cleared = false;
    await this.disk.mkdir(this.options.dir, { recursive: true });
    for (const folder of await this.disk.entries(this.options.dir)) {
      if (!folder.isDirectory() || folder.isSymbolicLink()) continue;
      const threadId = folder.name;
      const saved = await this.disk
        .readFile(this.file(threadId, versions))
        .then(
          (text) => JSON.parse(text.toString()) as Manifest,
          () => null,
        );
      if (saved) {
        const marker = saved[deleted];
        if (marker && "gone" in marker) {
          this.manifests.set(threadId, { [deleted]: marker });
          await this.cleanDeleted(threadId);
          continue;
        }
        // A write cut short once it was recorded is finished, in a folder of
        // the bot's too, such as its history.
        for (const [path, entry] of Object.entries(saved))
          if (!("gone" in entry) && !scans(path)) {
            const file = this.file(threadId, path);
            const ready = await this.disk.lstat(`${file}.tmp`).catch(absent);
            if (ready?.size === entry.size && ready.mtimeMs === entry.mtime)
              await this.disk.rename(`${file}.tmp`, file);
          }
        // A thread's own file that is lost isn't listed, so a server that has
        // it hands it back; its library's count as removed, by a scan.
        for (const [path, entry] of Object.entries(saved))
          if (
            !("gone" in entry) &&
            !scans(path) &&
            !(await this.disk.lstat(this.file(threadId, path)).catch(absent))
          )
            delete saved[path];
        this.manifests.set(threadId, saved);
        continue;
      }
      // A thread from before servers: each of its files as of when it was last
      // written.
      const manifest: Manifest = {};
      for (const [path, info] of await this.walk(threadId, [""]))
        if (info.size <= this.limit())
          manifest[path] = {
            mtime: info.mtimeMs,
            size: info.size,
            v: [Math.floor(info.mtimeMs), this.options.hostId],
          };
      if (!manifest["bot.json"]) continue;
      this.manifests.set(threadId, manifest);
      await this.saveManifest(threadId);
    }
  }

  // The threads here, deleted ones left out.
  ids() {
    return [...this.manifests]
      .filter(([, manifest]) => manifest["bot.json"] && !manifest[deleted])
      .map(([id]) => id);
  }

  // The folders here that hold files: the threads', and the one they share once
  // it holds any.
  folders() {
    const shared = Object.values(this.manifests.get(sharedId) ?? {});
    return shared.some((entry) => !("gone" in entry))
      ? [...this.ids(), sharedId]
      : this.ids();
  }

  has(threadId: string, path: string) {
    const entry = this.manifests.get(threadId)?.[path];
    return Boolean(entry && !("gone" in entry));
  }

  // Whether a thread was deleted, whose id is never taken again.
  deleted(threadId: string) {
    return Boolean(this.manifests.get(threadId)?.[deleted]);
  }

  // The files of a thread's folder, with when each was written.
  paths(threadId: string) {
    return Object.entries(this.manifests.get(threadId) ?? {}).flatMap(
      ([path, entry]): [path: string, at: number][] =>
        "gone" in entry ? [] : [[path, entry.v[0]]],
    );
  }

  // The largest file that goes to a server from here, or to any without one.
  private limit(hostId = this.options.hostId) {
    return Math.min(
      this.options.largest(this.options.hostId),
      this.options.largest(hostId),
    );
  }

  // Whether a file stays here for its size, so a copy of it never goes to
  // a server that takes none larger than `limit`.
  private async stays(threadId: string, path: string, limit: number) {
    const info = await this.disk.lstat(this.file(threadId, path)).catch(absent);
    return Boolean(info?.isFile() && info.size > limit);
  }

  // Whether a folder on the way to a file in a thread's folder is a link, which
  // nothing is read through.
  private async linked(threadId: string, path: string) {
    const names = path.split("/").slice(0, -1);
    for (let at = 1; at <= names.length; at += 1) {
      const info = await this.disk
        .lstat(this.file(threadId, names.slice(0, at).join("/")))
        .catch(absent);
      if (info && !info.isDirectory()) return true;
    }
    return false;
  }

  // A file's every path and stats under the bot's folders, by path; one
  // removed while it is looked at is left out, and one that cannot be
  // read fails the walk. Links, to folders too, are not followed.
  private async walk(threadId: string, dirs: string[]) {
    const root = this.file(threadId);
    const found = new Map<string, Info>();
    const walk = async (dir: string) => {
      for (const entry of (await this.disk.entries(dir).catch(absent)) ?? []) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) {
          if (!skipped.has(entry.name)) await walk(full);
        } else if (
          entry.isFile() &&
          entry.name !== versions &&
          !entry.name.endsWith(".tmp")
        ) {
          const info = await this.disk.lstat(full).catch(absent);
          if (info?.isFile())
            found.set(relative(root, full).split(sep).join("/"), info);
        }
      }
    };
    for (const dir of dirs) {
      const info = await this.disk.lstat(join(root, dir)).catch(absent);
      if (!dir || info?.isDirectory()) await walk(join(root, dir));
    }
    return found;
  }

  // Settles once the changes to a thread's folder asked for so far are made.
  settled(threadId: string) {
    return (this.changes.get(threadId) ?? Promise.resolve()).then(
      () => {},
      () => {},
    );
  }

  // Makes a change to a thread's folder once those before it are made, unless
  // this computer let its copies go meanwhile.
  private change<T>(threadId: string, make: () => Promise<T>) {
    const made = (this.changes.get(threadId) ?? Promise.resolve())
      .catch(() => {})
      .then(() => {
        if (this.cleared) throw new Error("This computer keeps no threads.");
        return make();
      });
    this.changes.set(threadId, made);
    return made;
  }

  private async saveManifest(
    threadId: string,
    manifest = this.manifests.get(threadId) ?? {},
  ) {
    const path = this.file(threadId, versions);
    await this.disk.mkdir(dirname(path), { recursive: true });
    await this.disk.writeFile(`${path}.tmp`, JSON.stringify(manifest));
    await this.disk.rename(`${path}.tmp`, path);
  }

  // The next version of a file, after the one here, in its term.
  private next(threadId: string, path: string, term = 0): Version {
    const before = this.manifests.get(threadId)?.[path]?.v[0] ?? 0;
    const at = Math.max(Date.now(), before + 1);
    return term ? [at, this.options.hostId, term] : [at, this.options.hostId];
  }

  // Records a file's version as the file is now, or as a scan found it
  // (`found`, null when it found none); anything but a regular file counts
  // as removed.
  private async record(
    threadId: string,
    path: string,
    v: Version,
    found?: Info | null,
    members?: Members,
  ) {
    const manifest = this.manifests.get(threadId) ?? {};
    this.manifests.set(threadId, manifest);
    const before = manifest[path];
    const info =
      found === undefined
        ? await this.disk
            .lstat(this.file(threadId, path))
            .then((stats) => (stats.isFile() ? stats : null), absent)
        : found;
    manifest[path] = info
      ? { mtime: info.mtimeMs, size: info.size, v, members }
      : { gone: true, v };
    try {
      await this.saveManifest(threadId);
    } catch (error) {
      // As it is on the disk still.
      if (before) manifest[path] = before;
      else delete manifest[path];
      throw error;
    }
    // Takes the record back, for a file that couldn't be put in its place.
    return () => {
      if (before) manifest[path] = before;
      else delete manifest[path];
      return this.saveManifest(threadId);
    };
  }

  // A file as it travels, or null when it does not: too large, or gone
  // since it was recorded, which the next scan records. One that cannot be
  // read now fails, to be sent again later.
  private async encode(threadId: string, path: string, limit: number) {
    const file = this.file(threadId, path);
    if (sealed(path)) {
      const saved = await this.readOwn(file);
      return saved
        ? Buffer.from(JSON.stringify(await this.disk.unseal(saved))).toString(
            "base64",
          )
        : null;
    }
    const info = await this.disk.lstat(file).catch(absent);
    if (
      !info?.isFile() ||
      info.size > limit ||
      (await this.linked(threadId, path))
    )
      return null;
    return (await this.readOwn(file))?.toString("base64") ?? null;
  }

  // On a file system that doesn't tell letters' case apart, a folder on
  // the way to a path named only in another case takes the path's case, so
  // what is here is spelled as it is on the server it came from.
  private async spell(threadId: string, path: string) {
    const names = path.split("/").slice(0, -1);
    for (let at = 0; at < names.length; at += 1) {
      const parent = this.file(threadId, names.slice(0, at).join("/"));
      const name = names[at]!;
      const here = await this.names(parent);
      if (!here || here.includes(name)) continue;
      const other = here.find(
        (each) => each.toLowerCase() === name.toLowerCase(),
      );
      // Only where that case is the same folder, not one of its own.
      if (other && (await this.disk.lstat(join(parent, name)).catch(absent)))
        await this.disk.rename(join(parent, other), join(parent, name));
    }
  }

  // Whether a path is here with every name in it spelled as given.
  private async spelled(threadId: string, path: string) {
    const names = path.split("/");
    for (let at = 0; at < names.length; at += 1) {
      // A folder that can't be read fails, so the copy comes again.
      const here = await this.names(
        this.file(threadId, names.slice(0, at).join("/")),
      );
      if (!here?.includes(names[at]!)) return false;
    }
    return true;
  }

  private async put(threadId: string, path: string, data: string | null) {
    const file = this.file(threadId, path);
    if (data === null) {
      // Only the file at that very path, every name in it as spelled, not
      // one in another case that a file system not telling them apart
      // takes for it; a folder at its path now holds newer files, which
      // stay.
      if (
        (await this.spelled(threadId, path)) &&
        !(await this.disk.lstat(file).catch(absent))?.isDirectory()
      )
        await this.disk.rm(file, { force: true });
      return;
    }
    await this.spell(threadId, path);
    await this.disk.mkdir(dirname(file), { recursive: true });
    const bytes = Buffer.from(data, "base64");
    if (sealed(path)) {
      await this.disk.writeSealed(file, JSON.parse(bytes.toString()));
      return;
    }
    // Written beside it under a short name of its own, so a name near the
    // file system's limit still takes the ".tmp".
    const written = join(
      dirname(file),
      `.${randomBytes(6).toString("hex")}.tmp`,
    );
    try {
      await this.disk.writeFile(written, bytes);
      // A folder the file took the place of goes once it holds no files,
      // only folders they left.
      if ((await this.disk.lstat(file).catch(absent))?.isDirectory())
        await removeFolders(this.disk, file);
      await this.disk.rename(written, file);
    } finally {
      await this.disk.rm(written, { force: true });
    }
  }

  // Sends a file as it was just written to every other server, settling with
  // whether each has it. Called while the change is made, so each server gets
  // the changes in the order they were made; one a copy of a thread failed to
  // reach gets none of that thread after it until it is handed what it missed.
  // The file goes as it is when its turn comes, with the version it has then,
  // so at most one waits in memory for each server.
  private send(threadId: string, path: string) {
    return Promise.all(
      this.options.servers().map((hostId) => {
        const sent = (this.queues.get(hostId) ?? Promise.resolve())
          .catch(() => {})
          .then(async () => {
            const { signal } = this.sending;
            signal.throwIfAborted();
            if (this.behindOn(hostId, threadId)) {
              this.note(this.missed, hostId, threadId);
              return false;
            }
            const copy = await this.copy(threadId, path, this.limit(hostId));
            // It stays for its size. A thread's own file that does reached no
            // one.
            if (!copy) return path.includes("/");
            await this.options.send(hostId, copy, signal);
            return true;
          })
          .catch(() => {
            this.note(this.behind, hostId, threadId);
            this.note(this.missed, hostId, threadId);
            return false;
          });
        this.queues.set(hostId, sent);
        return sent;
      }),
    ).then((reached) => reached.every(Boolean));
  }

  // A file written here, recorded as a new version of it, on its way to
  // the others.
  private async mine(
    threadId: string,
    path: string,
    term?: number,
    found?: Info | null,
  ) {
    const v = this.next(threadId, path, term);
    await this.record(threadId, path, v, found);
    return { sent: this.send(threadId, path) };
  }

  // Writes one of a thread's files, as JSON, this server being its writer: the
  // data `value` gives when the change is made, in its term, or nothing when it
  // gives nothing or the bot was deleted meanwhile. `kept` is called once it is
  // written here, before any other change of the bot. Settles with whether it
  // wrote, and whether every other server online has it. It is written once it
  // is recorded: what is ready beside the file then takes its place, at the
  // next start if not now (`load`), and one that failed before that leaves the
  // file as it was.
  async write(
    threadId: string,
    path: string,
    value: () =>
      | { data: unknown; term?: number; kept?: () => void }
      | undefined,
  ) {
    const { sent } = await this.change(threadId, async () => {
      const made = value();
      if (made === undefined || this.manifests.get(threadId)?.[deleted])
        return { sent: null };
      const file = this.file(threadId, path);
      await this.disk.mkdir(dirname(file), { recursive: true });
      const v = this.next(threadId, path, made.term);
      const text =
        !sealed(path) || grouped(path) ? JSON.stringify(made.data) : null;
      let members: Members | undefined;
      if (grouped(path)) {
        const before = !this.has(threadId, path)
          ? null
          : sealed(path)
            ? await this.opened(threadId, path)
            : ((await this.readOwn(file))?.toString() ?? null);
        members = memberVersions(
          this.manifests.get(threadId)?.[path],
          before,
          text!,
          v,
        );
      }
      if (sealed(path)) {
        await this.disk.writeSealed(
          file,
          text === null ? made.data : JSON.parse(text),
        );
        await this.record(threadId, path, v, undefined, members);
      } else {
        const ready = `${file}.tmp`;
        await this.disk.writeFile(ready, text!);
        const undo = await this.record(
          threadId,
          path,
          v,
          await this.disk.lstat(ready),
          members,
        );
        try {
          await this.disk.rename(ready, file);
        } catch (error) {
          await Promise.allSettled([
            undo(),
            this.disk.rm(ready, { force: true }),
          ]);
          throw error;
        }
      }
      made.kept?.();
      return { sent: this.send(threadId, path) };
    });
    return sent === null
      ? { reached: false, wrote: false }
      : { reached: await sent, wrote: true };
  }

  // What changed in the bot's library and whiteboard since they were last
  // looked at here, sent on to the other servers, settling with how many
  // files did. A file grown too large to go keeps the version the others
  // have.
  async scan(threadId: string) {
    const { changed, sent } = await this.change(threadId, async () => {
      const manifest = this.manifests.get(threadId) ?? {};
      if (manifest[deleted]) return { changed: 0, sent: null };
      const found = await this.walk(threadId, scanned);
      // Removals first, so a file renamed only in its letters' case
      // isn't removed after its new name on a server that doesn't tell
      // them apart.
      const changed: string[] = [];
      for (const [path, entry] of Object.entries(manifest))
        if (
          !("gone" in entry) &&
          scanned.some((dir) => path.startsWith(`${dir}/`)) &&
          !found.has(path)
        )
          changed.push(path);
      for (const [path, info] of found) {
        const entry = manifest[path];
        if (
          info.size <= this.limit() &&
          (!entry ||
            "gone" in entry ||
            entry.size !== info.size ||
            entry.mtime !== info.mtimeMs)
        )
          changed.push(path);
      }
      const sending: Promise<unknown>[] = [];
      for (const path of changed)
        sending.push(
          (await this.mine(threadId, path, undefined, found.get(path) ?? null))
            .sent,
        );
      return { changed: changed.length, sent: Promise.all(sending) };
    });
    await sent;
    return changed ?? 0;
  }

  // Record the deletion before removing even one file. A crash must leave
  // either the whole thread or the marker, never a gap that a peer can fill.
  private async markDeleted(threadId: string, v: Version) {
    const folder = await this.disk.lstat(this.file(threadId)).catch(absent);
    if (folder && !folder.isDirectory())
      throw new Error("The thread's folder was replaced.");
    const marker: Manifest = { [deleted]: { gone: true, v } };
    await this.saveManifest(threadId, marker);
    this.manifests.set(threadId, marker);
    await this.cleanDeleted(threadId);
  }

  // A file still open can wait for the next start. Never let cleanup keep
  // the committed deletion from reaching the other computers.
  private async cleanDeleted(threadId: string) {
    const entries = await this.disk
      .entries(this.file(threadId))
      .catch(() => []);
    for (const entry of entries) {
      if (entry.name === versions) continue;
      await this.disk
        .rm(this.file(threadId, entry.name), {
          force: true,
          recursive: true,
        })
        .catch(() => {});
    }
  }

  async delete(threadId: string) {
    const { sent } = await this.change(threadId, async () => {
      await this.markDeleted(threadId, this.next(threadId, deleted));
      return { sent: this.send(threadId, deleted) };
    });
    await sent;
  }

  manifest(): Manifests {
    return Object.fromEntries(
      [...this.manifests].map(([threadId, manifest]) => [
        threadId,
        Object.fromEntries(
          Object.entries(manifest).map(([path, entry]) => [path, entry.v]),
        ),
      ]),
    );
  }

  // A file as it is here, with its version, read as a change is made so
  // the two are of the same moment: null when it stays for its size, which is
  // not its removal. One recorded that isn't there any more fails, until a
  // scan records that.
  copy(
    threadId: string,
    path: string,
    limit = this.limit(),
  ): Promise<Copy | null> {
    return this.change(threadId, async () => {
      const entry = this.manifests.get(threadId)?.[path];
      if (entry && "gone" in entry)
        return { threadId, data: null, path, v: entry.v };
      const data = entry ? await this.encode(threadId, path, limit) : null;
      if (entry && data !== null)
        return { threadId, data, path, v: entry.v, members: entry.members };
      if (entry && (await this.stays(threadId, path, limit))) return null;
      throw new Error("That file isn't there to send.");
    });
  }

  // A file another server sent, taken when it is newer than the one here.
  apply(copy: Copy) {
    return this.change(copy.threadId, () => this.take(copy));
  }

  private async take({ threadId, data, path, v, members }: Copy) {
    const manifest = this.manifests.get(threadId);
    if (manifest?.[deleted] || !newer(v, manifest?.[path]?.v)) return;
    if (path === deleted) {
      await this.markDeleted(threadId, v);
      await this.options.onApplied(threadId, path);
      return;
    }
    if (!inFolder(path)) throw new Error("That is not a thread's file.");
    // Nothing is written through a folder a link took the place of here: a
    // file's removal is only recorded, and its contents fail, so the server
    // sending it keeps its own.
    if (await this.linked(threadId, path)) {
      if (data !== null)
        throw new Error(
          `A link takes the place of a folder of ${path} on this server.`,
        );
      await this.record(threadId, path, v, null);
      return;
    }
    // A file here too large to go is its only copy: it stays, and counts
    // as the version sent, which goes beside it, so neither is lost.
    const here = await this.disk.lstat(this.file(threadId, path)).catch(absent);
    if (here?.isFile() && here.size > this.limit()) {
      if (data !== null) {
        let kept = beside(path, v[1]);
        for (let copy = 2; ; copy += 1) {
          const taken =
            this.has(threadId, kept) ||
            (await this.disk.lstat(this.file(threadId, kept)).catch(absent));
          if (!taken) break;
          kept = beside(path, v[1], copy);
        }
        await this.put(threadId, kept, data);
        void (await this.mine(threadId, kept)).sent;
      }
      // A removal is recorded as one, for the other servers to have from
      // here too; the file stays, as its size keeps it from going. So is a
      // file of a name this one has only in another case, where case isn't
      // told apart, which is kept beside it.
      await this.record(
        threadId,
        path,
        v,
        data === null || !(await this.spelled(threadId, path))
          ? null
          : undefined,
      );
      return;
    }
    // What a write here lacks of an older one is kept, and sent back on:
    // the file here, never what a link in its place leads to.
    const older =
      data === null ||
      scans(path) ||
      !this.has(threadId, path) ||
      !(
        await this.disk.lstat(this.file(threadId, path)).catch(absent)
      )?.isFile()
        ? null
        : sealed(path)
          ? await this.opened(threadId, path)
          : ((await this.readOwn(this.file(threadId, path)))?.toString() ??
            null);
    const previous = manifest?.[path];
    let merged: string | null = null;
    if (older !== null) {
      const incoming = Buffer.from(data!, "base64").toString();
      if (
        grouped(path) &&
        members &&
        previous &&
        !("gone" in previous) &&
        previous.members
      ) {
        const both = mergeMembers(
          path,
          older,
          previous.members,
          incoming,
          members,
        );
        if (both) {
          merged = both.text;
          members = both.members;
        }
      } else merged = this.options.merge(path, older, incoming);
    }
    if (merged === null) {
      await this.put(threadId, path, data);
      // A removal is recorded as such, not as what another spelling of its
      // path finds where letters' case isn't told apart.
      await this.record(
        threadId,
        path,
        v,
        data === null ? null : undefined,
        members,
      );
    } else {
      const ours: Version = [
        Math.max(Date.now(), v[0] + 1),
        this.options.hostId,
      ];
      const both = Buffer.from(merged).toString("base64");
      await this.put(threadId, path, both);
      await this.record(threadId, path, ours, undefined, members);
      void this.send(threadId, path);
    }
    await this.options.onApplied(threadId, path);
  }

  // Takes what another server has newer than here, each thread's library before
  // its own files. A file that could not be had leaves the rest to be taken,
  // and the server to catch up with again.
  async catchUp(hostId: string) {
    this.catchingUp += 1;
    this.uncaught.delete(hostId);
    const failures: unknown[] = [];
    try {
      const theirs = await this.options.manifest(hostId);
      const wanted = Object.entries(theirs)
        .flatMap(([threadId, files]) => {
          const ours = this.manifests.get(threadId);
          if (ours?.[deleted]) return [];
          return (files[deleted] ? [deleted] : Object.keys(files))
            .filter((path) => newer(files[path]!, ours?.[path]?.v))
            .map((path) => ({ threadId, path, v: files[path]! }));
        })
        .sort((a, b) => byFolder(a.path, b.path));
      // A thread whose library did not all come takes none of its own files
      // this time, nor a file newer than the one listed, which may refer to
      // library files this pass did not take. A library file that failed is
      // tried once more after the rest, as one taking the place of a folder
      // whose files had not gone yet.
      const short = new Set<string>();
      const take = async ({ threadId, path, v }: (typeof wanted)[number]) => {
        const copy = await this.options.fetch(hostId, threadId, path);
        if (copy && !sameVersion(copy.v, v)) {
          this.uncaught.add(hostId);
          return false;
        }
        if (copy) await this.apply(copy);
        return true;
      };
      const again: typeof wanted = [];
      for (const each of wanted.filter(({ path }) => path.includes("/")))
        try {
          if (!(await take(each))) short.add(each.threadId);
        } catch {
          again.push(each);
        }
      for (const each of again)
        try {
          if (!(await take(each))) short.add(each.threadId);
        } catch (error) {
          failures.push(error);
          short.add(each.threadId);
        }
      for (const each of wanted.filter(({ path }) => !path.includes("/")))
        try {
          if (!short.has(each.threadId)) await take(each);
        } catch (error) {
          failures.push(error);
        }
    } catch (error) {
      failures.push(error);
    } finally {
      this.catchingUp -= 1;
    }
    if (!failures.length) return;
    this.uncaught.add(hostId);
    this.options.onBehind(hostId, failures[0]);
  }

  // Sends another server what it has older than here, each thread's library
  // before its own files: what a copy failed to bring it, or every thread
  // before this computer lets its copies go. Settles with the threads it did
  // not send all it listed of, none when it did.
  async hand(hostId: string) {
    const theirs = await this.options.manifest(hostId);
    const older = [...this.manifests]
      .flatMap(([threadId, manifest]) =>
        Object.entries(manifest)
          .filter(([path, entry]) => newer(entry.v, theirs[threadId]?.[path]))
          .map(([path, entry]) => ({
            threadId,
            gone: "gone" in entry,
            path,
            v: entry.v,
          })),
      )
      // Removals first, so a file or folder that took another's place
      // finds it gone.
      .sort(
        (a, b) => byFolder(a.path, b.path) || Number(b.gone) - Number(a.gone),
      );
    // A file written since the list was made waits for the next pass, as it may
    // refer to library files this one leaves out; a thread whose library did
    // not all go sends none of its own files this time.
    const short = new Set<string>();
    for (const { threadId, path, v } of older)
      try {
        if (!path.includes("/") && short.has(threadId)) continue;
        const copy = await this.copy(threadId, path, this.limit(hostId));
        if (!copy) continue;
        if (!sameVersion(copy.v, v)) {
          short.add(threadId);
          continue;
        }
        await this.options.send(hostId, copy, this.sending.signal);
      } catch {
        // One listed that isn't there to go may come back as it was: it goes
        // next pass.
        short.add(threadId);
      }
    return short;
  }

  // Another server is online again, or for the first time: each takes
  // what the other wrote while they could not reach each other, this one
  // first, and hands it what it missed in the background. Copies made
  // meanwhile wait for the handing, so none overtakes what it missed.
  async meet(hostId: string) {
    this.meetings.set(hostId, (this.meetings.get(hostId) ?? 0) + 1);
    this.behind.set(hostId, new Set(["*"]));
    await this.catchUp(hostId);
    void this.handMissed(hostId);
  }

  // Hands a server behind what it missed, again, a few times at most, while
  // copies made meanwhile skip it or files change on the way, then sends it
  // copies again; else it is handed again next time. One handing at a time per
  // server, which alone lets copies of its threads go again, those it handed
  // all of.
  private handMissed(hostId: string) {
    let handing = this.handing.get(hostId);
    if (!handing) {
      handing = this.handMissedNow(hostId).finally(() =>
        this.handing.delete(hostId),
      );
      this.handing.set(hostId, handing);
    }
    return handing;
  }

  private async handMissedNow(hostId: string) {
    try {
      for (let pass = 0; pass < 5; pass += 1) {
        const meeting = this.meetings.get(hostId);
        this.missed.delete(hostId);
        const short = await this.hand(hostId);
        if (meeting !== this.meetings.get(hostId)) continue;
        for (const threadId of this.missed.get(hostId) ?? [])
          short.add(threadId);
        if (!short.size) {
          this.behind.delete(hostId);
          return;
        }
        this.behind.set(hostId, short);
      }
    } catch {
      // Handed again next time.
    }
  }

  // Whether copies are on their way, or wait to be tried again, here or to a
  // server online.
  pending() {
    return (
      this.retrying !== null ||
      this.handing.size > 0 ||
      this.options
        .servers()
        .some((id) => this.behind.has(id) || this.uncaught.has(id))
    );
  }

  // Tries again what failed: handing each server a copy failed to reach
  // what it missed, and catching up with those it could not.
  retry() {
    this.retrying ??= this.retryAll().finally(() => {
      this.retrying = null;
    });
    return this.retrying;
  }

  private async retryAll() {
    const online = new Set(this.options.servers());
    for (const hostId of [...this.behind.keys()])
      if (online.has(hostId)) await this.handMissed(hostId);
    for (const hostId of [...this.uncaught])
      if (online.has(hostId)) await this.catchUp(hostId);
  }

  // The files of the threads here too large to go to a server, or to any
  // without one, their own as well as their libraries', which stay only here,
  // by their paths on this computer.
  async large(hostId?: string) {
    const found: string[] = [];
    for (const threadId of this.folders())
      for (const [path, info] of await this.walk(threadId, [""]))
        if (info.size > this.limit(hostId))
          found.push(this.file(threadId, path));
    return found;
  }

  // This computer keeps no threads: once the changes already under way are
  // made, nothing changes its copies again, a copy still coming included.
  async clear() {
    this.cleared = true;
    await Promise.allSettled(this.changes.values());
    this.manifests.clear();
    this.changes.clear();
    this.behind.clear();
    this.missed.clear();
    this.uncaught.clear();
    await this.disk.rm(this.options.dir, { force: true, recursive: true });
  }
}
