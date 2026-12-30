import * as Clipboard from "expo-clipboard";
import { useState } from "react";
import { Alert } from "react-native";

import type { Team } from "../../src/shared/features/team";
import type { BotChange, Thread } from "@wrkrsh/multibots-runtime";
import {
  call,
  messageOf,
  store,
  teamsKey,
  threadsKey,
  type Chat,
  type ThreadList,
} from "./data";

export const showError = (error: unknown) =>
  Alert.alert("Something went wrong", messageOf(error));

// Show the copied state only while the text still matches.
export const useCopy = (text: string) => {
  const [copied, setCopied] = useState<string | null>(null);
  const copy = () =>
    Clipboard.setStringAsync(text).then(() => setCopied(text), showError);
  return { copied: copied === text, copy };
};

// Shows a change at once, ahead of the computer; if the computer refuses it or
// can't be reached, says why, puts back what was there unless something changed
// since, and reads what the computer has again.
export const change = <T>(
  key: string,
  edit: (value: T) => T,
  request: Promise<unknown>,
) => {
  const before = store.get(key) as T;
  store.patch(key, edit);
  const after = store.get(key);
  request.catch((error: unknown) => {
    if (store.get(key) === after) store.patch<T>(key, () => before);
    void store.refresh(key);
    showError(error);
  });
};

// The bot itself, in every thread.
export const updateBot = (edit: BotChange) =>
  change<ThreadList>(
    threadsKey,
    (list) => ({ ...list, bot: { ...list.bot, ...edit } }),
    call({ type: "bot.update", ...edit }),
  );

const editThread = (
  id: string,
  edit: Partial<Thread>,
  request: Promise<unknown>,
) =>
  change<ThreadList>(
    threadsKey,
    (list) => ({
      ...list,
      threads: list.threads.map((each) =>
        each.id === id ? { ...each, ...edit } : each,
      ),
    }),
    request,
  );

export const updateThread = (
  { id }: Thread,
  edit: { instructions?: string; title?: string },
) =>
  editThread(id, edit, call({ threadId: id, type: "thread.update", ...edit }));

export const pickIcon = ({ id }: Thread, icon: string) =>
  editThread(
    id,
    { icon },
    call({
      threadId: id,
      feature: "icons",
      input: { icon },
      name: "set",
      type: "feature",
    }),
  );

export const pin = ({ kind, thread: { id } }: Chat, pinned: boolean) => {
  const pinnedAt = pinned ? Date.now() : null;
  const request = call({ pinned, threadId: id, type: "thread.update" });
  if (kind === "team")
    change<Team[]>(
      teamsKey,
      (teams) =>
        teams.map((each) =>
          each.chat.id === id
            ? { ...each, chat: { ...each.chat, pinnedAt } }
            : each,
        ),
      request,
    );
  else editThread(id, { pinnedAt }, request);
};

// A new thread, listed as it opens; the bot names it once it is clear what it
// is for.
export const startThread = async () => {
  const thread = await call({ type: "thread.create" });
  store.patch<ThreadList>(threadsKey, (list) =>
    list.threads.some(({ id }) => id === thread.id)
      ? list
      : { ...list, threads: [...list.threads, thread] },
  );
  return thread;
};

// Asks first; true once the thread is gone.
export const remove = ({ id, title }: Thread) =>
  new Promise<boolean>((done) =>
    Alert.alert(
      `Delete ${title ?? "this thread"}?`,
      "Its conversation, routines and files go with it.",
      [
        { onPress: () => done(false), style: "cancel", text: "Cancel" },
        {
          onPress: () =>
            call({ threadId: id, type: "thread.delete" }).then(
              () => done(true),
              (error: unknown) => {
                showError(error);
                done(false);
              },
            ),
          style: "destructive",
          text: "Delete",
        },
      ],
    ),
  );
