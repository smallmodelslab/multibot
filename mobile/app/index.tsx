import { router, Stack } from "expo-router";
import { useRef, useState } from "react";
import {
  Pressable,
  ScrollView,
  Text,
  useWindowDimensions,
  View,
} from "react-native";
import Swipeable, {
  type SwipeableMethods,
} from "react-native-gesture-handler/ReanimatedSwipeable";

import { botPreview, listTime } from "../../src/shared/preview";
import { draftsWaiting } from "@wrkrsh/multibots-runtime";
import { pin, showError, startThread } from "../src/actions";
import { ChatAvatar } from "../src/bot-avatar";
import {
  doingIn,
  outdated,
  store,
  threadsKey,
  useChats,
  useComputers,
  useFailure,
  useSeen,
  useTeamsFresh,
  type Chat,
} from "../src/data";
import { Failure } from "../src/failure";
import { colors, Note, Icon } from "../src/ui";

// Pinned ones first, as they were pinned, then by when they last did
// something, newest first.
const activity = ({ thread }: Chat) => thread.last?.at ?? thread.createdAt;
const inOrder = (chats: Chat[]) => [
  ...chats
    .filter(({ thread }) => thread.pinnedAt !== null)
    .sort((a, b) => a.thread.pinnedAt! - b.thread.pinnedAt!),
  ...chats
    .filter(({ thread }) => thread.pinnedAt === null)
    .sort((a, b) => activity(b) - activity(a)),
];

// The row swiped open, which closes once the user goes on to something else.
let swiped: SwipeableMethods | null = null;
const closeSwiped = () => {
  swiped?.close();
  swiped = null;
};

const open = (id: string) => {
  closeSwiped();
  router.push(`/threads/${id}`);
};

// Why nothing can be said in it now, what the bot is doing there, or what was
// said last.
const lineOf = ({ hold, thread }: Chat) =>
  hold ?? doingIn(thread) ?? botPreview(thread);

// What the dot of one says, for who can't see it.
const waitingHint = ({ thread }: Chat) =>
  thread.drafts ? `${draftsWaiting(thread.drafts)}.` : undefined;

const Dot = ({ shown }: { shown: boolean }) => (
  <View
    accessibilityLabel={shown ? "Unread" : undefined}
    style={{
      backgroundColor: shown ? colors.blue : "transparent",
      borderRadius: 5,
      height: 10,
      width: 10,
    }}
  />
);

// The bot, which is its main thread.
const Main = ({ chat, unread }: { chat: Chat; unread: boolean }) => {
  const line = lineOf(chat);
  return (
    <Pressable
      accessibilityHint={waitingHint(chat)}
      onPress={() => open(chat.thread.id)}
      style={({ pressed }) => ({
        alignItems: "center",
        gap: 6,
        opacity: pressed ? 0.6 : 1,
        paddingHorizontal: 32,
      })}
    >
      <ChatAvatar chat={chat} size={112} />
      <View style={{ alignItems: "center", flexDirection: "row", gap: 8 }}>
        {unread ? <Dot shown /> : null}
        <Text
          numberOfLines={1}
          style={{
            color: colors.label,
            flexShrink: 1,
            fontSize: 28,
            fontWeight: "700",
          }}
        >
          {chat.title}
        </Text>
      </View>
      {line ? (
        <Text
          numberOfLines={2}
          style={{
            color: colors.secondary,
            fontSize: 15,
            lineHeight: 20,
            textAlign: "center",
          }}
        >
          {line}
        </Text>
      ) : null}
    </Pressable>
  );
};

const Action = ({
  color,
  icon,
  label,
  onPress,
}: {
  color: string;
  icon: "pin.fill" | "pin.slash.fill" | "trash.fill";
  label: string;
  onPress: () => void;
}) => (
  <Pressable
    accessibilityLabel={label}
    onPress={onPress}
    style={{
      alignItems: "center",
      backgroundColor: color,
      justifyContent: "center",
      width: 80,
    }}
  >
    <Icon color="white" name={icon} size={22} />
  </Pressable>
);

// A thread by its title and icon, or a team bot or, among what a search finds,
// the bot itself by its face, each as tall as Messages has them. The main
// thread stays as it is, and a team bot is deleted or left from a computer.
const ChatRow = ({
  chat,
  now,
  unread,
}: {
  chat: Chat;
  now: number;
  unread: boolean;
}) => {
  const { hold, kind, thread, title } = chat;
  const pinned = thread.pinnedAt !== null;
  const line = lineOf(chat);
  const { fontScale } = useWindowDimensions();
  const row = useRef<SwipeableMethods>(null);
  return (
    <Swipeable
      enabled={kind !== "main"}
      friction={2}
      onSwipeableOpenStartDrag={() => {
        if (swiped !== row.current) closeSwiped();
        swiped = row.current;
      }}
      ref={row}
      renderLeftActions={(_progress, _translation, swipeable) => (
        <Action
          color="#FF9F0A"
          icon={pinned ? "pin.slash.fill" : "pin.fill"}
          label={`${pinned ? "Unpin" : "Pin"} ${title}`}
          onPress={() => {
            swipeable.close();
            pin(chat, !pinned);
          }}
        />
      )}
    >
      <Pressable
        accessibilityHint={waitingHint(chat)}
        onPress={() => open(thread.id)}
        style={({ pressed }) => ({
          alignItems: "center",
          backgroundColor: pressed ? colors.fill : colors.background,
          flexDirection: "row",
          gap: 8,
          minHeight: 24 + 62 * fontScale,
          paddingLeft: 8,
        })}
      >
        <Dot shown={unread} />
        <ChatAvatar chat={chat} size={45} />
        <View
          style={{
            alignSelf: "stretch",
            borderBottomColor: colors.separator,
            borderBottomWidth: 0.5,
            flex: 1,
            gap: 2,
            marginLeft: 4,
            marginRight: 16,
            paddingVertical: 12,
          }}
        >
          <View style={{ alignItems: "center", flexDirection: "row", gap: 6 }}>
            <Text
              numberOfLines={1}
              style={{
                color: hold ? colors.secondary : colors.label,
                flex: 1,
                fontSize: 17,
                fontWeight: "600",
              }}
            >
              {title}
            </Text>
            {pinned && kind !== "main" ? (
              <Icon color={colors.tertiary} name="pin.fill" size={13} />
            ) : null}
            {thread.last ? (
              <Text
                numberOfLines={1}
                style={{ color: colors.secondary, fontSize: 15 }}
              >
                {listTime(thread.last.at, now)}
              </Text>
            ) : null}
            <Icon color={colors.tertiary} name="chevron.right" size={13} />
          </View>
          {line ? (
            <Text
              numberOfLines={2}
              style={{ color: colors.secondary, fontSize: 15, lineHeight: 20 }}
            >
              {line}
            </Text>
          ) : null}
        </View>
      </Pressable>
    </Swipeable>
  );
};

// The bot with its threads, then the team bots the user is in.
export default function Home() {
  const { hosts, offline } = useComputers();
  const chats = useChats();
  const failure = useFailure(threadsKey);
  const seen = useSeen();
  const [query, setQuery] = useState("");
  const [starting, setStarting] = useState(false);
  useTeamsFresh();
  const now = Date.now();
  const typed = query.trim().toLowerCase();
  const servers = hosts.filter(({ serves }) => serves);
  const usable = servers.some((host) => !outdated(host));
  const unread = ({ thread: { id, last } }: Chat) =>
    last?.role === "bot" && !last.known && seen[id] !== last.id;
  const main = chats.find(({ kind }) => kind === "main");
  const found = (chat: Chat) =>
    `${chat.title} ${chat.thread.last?.text ?? ""}`
      .toLowerCase()
      .includes(typed);
  const rows = (kind: Chat["kind"]) =>
    inOrder(chats.filter((chat) => chat.kind === kind && found(chat)));
  const lists = [
    typed ? [...rows("main"), ...rows("thread")] : rows("thread"),
    rows("team"),
  ].filter((list) => list.length);
  const start = () => {
    setStarting(true);
    startThread()
      .then(({ id }) => open(id), showError)
      .finally(() => setStarting(false));
  };

  return (
    <>
      <ScrollView
        contentContainerStyle={{ gap: 28, paddingBottom: 24, paddingTop: 8 }}
        contentInsetAdjustmentBehavior="automatic"
        onScrollBeginDrag={closeSwiped}
      >
        {usable && !failure ? null : (
          <View
            style={{
              alignItems: "center",
              gap: 14,
              paddingTop: chats.length ? 0 : 120,
            }}
          >
            {!hosts.length && !offline.length ? (
              <>
                <Note>Your bot lives on your computers.</Note>
                <Pressable onPress={() => router.push("/computers")}>
                  <Text
                    style={{
                      color: colors.blue,
                      fontSize: 17,
                      fontWeight: "600",
                    }}
                  >
                    Add a Computer
                  </Text>
                </Pressable>
              </>
            ) : !hosts.length ? (
              <Note>Can't reach your computers right now.</Note>
            ) : servers.length && !usable ? (
              servers.map((host) => <Note key={host.id}>{outdated(host)}</Note>)
            ) : failure ? (
              <Failure
                message={failure}
                onRetry={() => store.refresh(threadsKey)}
                title={
                  main
                    ? "Couldn't refresh your threads"
                    : "Couldn't load your threads"
                }
              />
            ) : null}
          </View>
        )}
        {main && !typed ? <Main chat={main} unread={unread(main)} /> : null}
        {lists.map((list) => (
          <View key={list[0]!.kind === "team" ? "team" : "threads"}>
            {list.map((chat) => (
              <ChatRow
                chat={chat}
                key={chat.thread.id}
                now={now}
                unread={unread(chat)}
              />
            ))}
          </View>
        ))}
      </ScrollView>
      <Stack.Toolbar placement="right">
        <Stack.Toolbar.Button
          accessibilityLabel="Computers"
          icon="desktopcomputer"
          onPress={() => router.push("/computers")}
        />
      </Stack.Toolbar>
      <Stack.SearchBar
        onChangeText={(event) => setQuery(event.nativeEvent.text)}
        placeholder="Search"
      />
      <Stack.Toolbar placement="bottom">
        <Stack.Toolbar.SearchBarSlot />
        <Stack.Toolbar.Button
          accessibilityHint={
            usable ? undefined : "None of your servers can be used now."
          }
          accessibilityLabel="New thread"
          disabled={!usable || starting}
          icon="square.and.pencil"
          onPress={start}
          separateBackground
        />
      </Stack.Toolbar>
    </>
  );
}
