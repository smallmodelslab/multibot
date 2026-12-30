import {
  Host as SwiftHost,
  Picker,
  Text as SwiftText,
} from "@expo/ui/swift-ui";
import { pickerStyle, tag } from "@expo/ui/swift-ui/modifiers";
import { Image } from "expo-image";
import { File, Paths } from "expo-file-system";
import { router, useIsFocused, useLocalSearchParams } from "expo-router";
import { useState, type ReactNode } from "react";
import {
  ActivityIndicator,
  Pressable,
  ScrollView,
  Switch,
  Text,
  TextInput,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { thinking } from "../../../../src/shared/attention";
import { describeTrigger } from "../../../../src/shared/routines";
import {
  accessoryNames,
  glasses,
  hats,
} from "../../../../src/avatars/appearance";
import { botColors } from "../../../../src/avatars/colors";
import type {
  Accessories,
  Bot,
  Host,
  ThreadDetail,
  VoiceSettings,
} from "@wrkrsh/multibots-runtime";
import { languages, speeds, voices } from "../../../../src/shared/voice";
import {
  pin,
  remove,
  showError,
  updateBot,
  updateThread,
} from "../../../src/actions";
import { ChatAvatar } from "../../../src/bot-avatar";
import {
  call,
  iconOf,
  store,
  threadKey,
  useBot,
  useChat,
  useFailure,
  useThreadDetail,
  useWhiteboardImage,
  whiteboardKey,
  type Chat,
} from "../../../src/data";
import { Failure } from "../../../src/failure";
import { openFile } from "../../../src/files";
import { LiveScreen } from "../../../src/live-screen";
import { TopBar } from "../../../src/top-bar";
import { colors, GlassButton, Group, Note, Row, Icon } from "../../../src/ui";

const tabs = [
  ["computer", "Computer"],
  ["whiteboard", "Whiteboard"],
  ["library", "Library"],
  ["details", "Details"],
] as const;
type Tab = (typeof tabs)[number][0];

const bytes = (size: number) =>
  size < 1024
    ? `${size} B`
    : size < 1024 * 1024
      ? `${Math.round(size / 1024)} KB`
      : `${(size / 1024 / 1024).toFixed(1)} MB`;

const Label = ({ children }: { children: string }) => (
  <Text style={{ color: colors.label, flex: 1, fontSize: 17 }}>{children}</Text>
);
const Value = ({ children }: { children: string }) => (
  <Text
    numberOfLines={1}
    selectable
    style={{ color: colors.secondary, flexShrink: 1, fontSize: 17 }}
  >
    {children}
  </Text>
);
const Title = ({ children }: { children: string }) => (
  <Text
    style={{
      color: colors.secondary,
      fontSize: 13,
      paddingBottom: 6,
      paddingHorizontal: 20,
    }}
  >
    {children}
  </Text>
);

const ComputerTab = ({
  detail,
  host,
  shown,
}: {
  detail: ThreadDetail;
  host: Host;
  shown: boolean;
}) => (
  <>
    {host.screen === "ready" ? (
      <LiveScreen hostId={host.id} shown={shown} />
    ) : host.screen === "blocked" ? (
      <Note>
        Your bot can use {host.name}'s screen once it is allowed there.
      </Note>
    ) : null}
    <Group>
      <Row first>
        <Label>Computer</Label>
        <Value>{host.name}</Value>
      </Row>
      <Row>
        <Label>System</Label>
        <Value>{host.os}</Value>
      </Row>
      <Row>
        <Label>Model</Label>
        <Value>{host.model ?? "No model set up"}</Value>
      </Row>
    </Group>
    {detail.commands.length ? (
      <View>
        <Title>Commands</Title>
        <Group>
          {detail.commands.toReversed().map((command, index) => (
            <Row first={index === 0} key={index}>
              <Text
                numberOfLines={2}
                selectable
                style={{
                  color: colors.label,
                  flex: 1,
                  fontFamily: "Menlo",
                  fontSize: 13,
                }}
              >
                {command}
              </Text>
            </Row>
          ))}
        </Group>
      </View>
    ) : null}
  </>
);

// The board the bot and the user draw on, as its computer draws it; it opens
// to zoom in.
const WhiteboardTab = ({ thread, title }: Chat) => {
  const image = useWhiteboardImage(thread.id);
  const failure = useFailure(whiteboardKey(thread.id));
  const [ratio, setRatio] = useState(4 / 3);
  if (image === undefined)
    return failure ? (
      <Failure
        message={failure}
        onRetry={() => store.refresh(whiteboardKey(thread.id))}
        title="Couldn't load the whiteboard"
      />
    ) : (
      <ActivityIndicator />
    );
  if (image === null) return <Note>Nothing drawn yet.</Note>;
  const open = async () => {
    // A title may hold what a file's name can't.
    const file = new File(
      Paths.cache,
      `${title.replace(/[/:]/g, "-")} whiteboard.png`,
    );
    await file.write(image, { encoding: "base64" });
    await file.preview();
  };
  return (
    <Pressable
      accessibilityLabel="Open the whiteboard"
      onPress={() => open().catch(showError)}
    >
      <Image
        contentFit="contain"
        onLoad={({ source }) => setRatio(source.width / source.height)}
        source={`data:image/png;base64,${image}`}
        style={{
          aspectRatio: ratio,
          backgroundColor: "#fff",
          borderCurve: "continuous",
          borderRadius: 22,
          width: "100%",
        }}
      />
    </Pressable>
  );
};

const LibraryTab = ({ detail, id }: { detail: ThreadDetail; id: string }) =>
  detail.files.length ? (
    <Group>
      {detail.files.map((file, index) => (
        <Row
          first={index === 0}
          key={file.path}
          onPress={() => openFile(id, file.path).catch(showError)}
        >
          <Icon color={colors.secondary} name="doc" />
          <Text
            ellipsizeMode="middle"
            numberOfLines={1}
            style={{ color: colors.label, flex: 1, fontSize: 17 }}
          >
            {file.path}
          </Text>
          <Text style={{ color: colors.secondary, fontSize: 15 }}>
            {bytes(file.size)}
          </Text>
        </Row>
      ))}
    </Group>
  ) : (
    <Note>No files yet.</Note>
  );

// One of the bot's settings, as a menu of what it can be.
const Setting = ({
  first = false,
  label,
  onChange,
  options,
  value,
}: {
  first?: boolean;
  label: string;
  onChange: (value: string) => void;
  options: [value: string, name: string][];
  value: string;
}) => (
  <Row first={first}>
    <Label>{label}</Label>
    <SwiftHost matchContents>
      <Picker
        modifiers={[pickerStyle("menu")]}
        onSelectionChange={(next: string) => onChange(next)}
        selection={value}
      >
        {options.map(([each, name]) => (
          <SwiftText key={each} modifiers={[tag(each)]}>
            {name}
          </SwiftText>
        ))}
      </Picker>
    </SwiftHost>
  </Row>
);

const Look = ({ bot: { accessories, hue } }: { bot: Bot }) => {
  const named = (values: readonly (keyof typeof accessoryNames)[]) =>
    values.map((each): [string, string] => [each, accessoryNames[each]]);
  const wear = (edit: Partial<Accessories>) =>
    updateBot({ accessories: { ...accessories, ...edit } });
  return (
    <Group>
      <Setting
        first
        label="Color"
        onChange={(value) => updateBot({ hue: Number(value) })}
        options={botColors.map((each) => [String(each.hue), each.name])}
        value={String(hue)}
      />
      <Setting
        label="Hat"
        onChange={(value) => wear({ hat: value as Accessories["hat"] })}
        options={named(hats)}
        value={accessories.hat}
      />
      <Setting
        label="Glasses"
        onChange={(value) => wear({ glasses: value as Accessories["glasses"] })}
        options={named(glasses)}
        value={accessories.glasses}
      />
    </Group>
  );
};

// Its voice is one of ChatGPT's, or of the speech server's when the main
// thread's computer speaks on the user's own model, where it may also keep the
// server's default.
const Voice = ({ bot: { voice }, host }: { bot: Bot; host: Host | null }) => {
  const set = (edit: Partial<VoiceSettings>) =>
    updateBot({ voice: { ...voice, ...edit } });
  const own = host?.voice?.kind === "own" ? host.voice.voices : null;
  return (
    <Group>
      {own ? (
        <Setting
          first
          label="Voice"
          onChange={(value) =>
            set({ ownVoice: value === "default" ? null : value })
          }
          options={[
            ["default", "Default"],
            ...own.map((each): [string, string] => [each, each]),
          ]}
          value={
            voice.ownVoice && own.includes(voice.ownVoice)
              ? voice.ownVoice
              : "default"
          }
        />
      ) : (
        <Setting
          first
          label="Voice"
          onChange={(value) => set({ voice: value })}
          options={voices.map((each) => [
            each,
            each[0]!.toUpperCase() + each.slice(1),
          ])}
          value={voice.voice}
        />
      )}
      <Setting
        label="Speed"
        onChange={(value) => set({ speed: value as VoiceSettings["speed"] })}
        options={Object.entries(speeds)}
        value={voice.speed}
      />
      <Setting
        label="Language"
        onChange={(value) => set({ language: value === "auto" ? null : value })}
        options={[
          ["auto", "Auto-detect"],
          ...languages.map((each): [string, string] => [each, each]),
        ]}
        value={voice.language ?? "auto"}
      />
    </Group>
  );
};

// A field that keeps what it says until it loses focus, then saves it.
const useField = (saved: string, save: (value: string) => void) => {
  const [draft, setDraft] = useState<string | null>(null);
  return {
    onBlur: () => {
      if (draft !== null && draft !== saved) save(draft);
      setDraft(null);
    },
    onChangeText: setDraft,
    value: draft ?? saved,
  };
};

const NameField = ({
  children,
  label,
  onSave,
  placeholder,
  saved,
}: {
  children?: ReactNode;
  label: string;
  onSave: (name: string) => void;
  placeholder?: string;
  saved: string;
}) => {
  const field = useField(saved, (value) => {
    if (value.trim()) onSave(value.trim());
  });
  return (
    <Group>
      <Row first>
        <TextInput
          {...field}
          accessibilityLabel={label}
          maxLength={60}
          placeholder={placeholder}
          placeholderTextColor={colors.tertiary}
          style={{ color: colors.label, flex: 1, fontSize: 17 }}
        />
      </Row>
      {children}
    </Group>
  );
};

const InstructionsField = ({
  onSave,
  placeholder,
  saved,
}: {
  onSave: (instructions: string) => void;
  placeholder: string;
  saved: string;
}) => (
  <Group>
    <TextInput
      {...useField(saved, onSave)}
      accessibilityLabel="Instructions"
      multiline
      placeholder={placeholder}
      placeholderTextColor={colors.tertiary}
      style={{
        color: colors.label,
        fontSize: 17,
        lineHeight: 22,
        minHeight: 110,
        paddingHorizontal: 20,
        paddingVertical: 14,
      }}
    />
  </Group>
);

const Routines = ({
  detail: { routines, webhooks },
  id,
}: {
  detail: ThreadDetail;
  id: string;
}) =>
  routines.length ? (
    <View>
      <Title>Routines</Title>
      <Group>
        {routines.map((routine, index) => (
          <Row
            first={index === 0}
            key={routine.id}
            onPress={() => router.push(`/threads/${id}/routines/${routine.id}`)}
          >
            <View style={{ flex: 1, gap: 2 }}>
              <Text style={{ color: colors.label, fontSize: 17 }}>
                {routine.title}
              </Text>
              <Text style={{ color: colors.secondary, fontSize: 15 }}>
                {describeTrigger(routine, webhooks[routine.id])}
              </Text>
            </View>
            <Switch
              onValueChange={(enabled) =>
                void call({
                  enabled,
                  routineId: routine.id,
                  threadId: id,
                  type: "routine.enable",
                }).catch(showError)
              }
              value={routine.enabled}
            />
          </Row>
        ))}
      </Group>
    </View>
  ) : null;

// The main thread goes by the bot, so its details are the bot's own, in every
// thread.
const MainDetails = ({
  bot,
  detail,
  host,
}: {
  bot: Bot;
  detail: ThreadDetail;
  host: Host | null;
}) => (
  <>
    <NameField
      label="Name"
      onSave={(name) => updateBot({ name })}
      saved={bot.name}
    />
    <Look bot={bot} />
    <InstructionsField
      onSave={(instructions) => updateBot({ instructions })}
      placeholder="How should it work, in every thread?"
      saved={bot.instructions}
    />
    <Routines detail={detail} id={bot.main} />
    <View>
      <Title>Voice chat</Title>
      <Voice bot={bot} host={host} />
    </View>
  </>
);

const ThreadDetails = ({
  chat,
  detail,
  host,
}: {
  chat: Chat;
  detail: ThreadDetail;
  host: Host | null;
}) => {
  const { kind, thread } = chat;
  const hold =
    host && !host.can?.includes("icons")
      ? `Update Multibot on ${host.name} first.`
      : null;
  return (
    <>
      {kind === "thread" ? (
        <>
          <NameField
            label="Thread name"
            onSave={(title) => updateThread(thread, { title })}
            placeholder={chat.title}
            saved={thread.title ?? ""}
          >
            <Row
              hold={hold}
              label="Icon"
              onPress={() => router.push(`/threads/${thread.id}/icon`)}
            >
              <Label>Icon</Label>
              <Icon color={colors.secondary} name={iconOf(thread)} size={22} />
              <Icon color={colors.tertiary} name="chevron.right" size={13} />
            </Row>
          </NameField>
          <InstructionsField
            onSave={(instructions) => updateThread(thread, { instructions })}
            placeholder="What's this thread for?"
            saved={thread.instructions}
          />
        </>
      ) : null}
      <Routines detail={detail} id={thread.id} />
      <Group>
        <Row first>
          <Label>Pinned</Label>
          <Switch
            onValueChange={(pinned) => pin(chat, pinned)}
            value={thread.pinnedAt !== null}
          />
        </Row>
      </Group>
      {kind === "thread" ? (
        <Group>
          <Row
            first
            onPress={() =>
              void remove(thread).then((gone) => gone && router.dismissTo("/"))
            }
          >
            <Text style={{ color: colors.red, fontSize: 17 }}>
              Delete Thread
            </Text>
          </Row>
        </Group>
      ) : null}
    </>
  );
};

// The page about a conversation, as Messages has a contact's: who answers in
// it, and tabs for the computer it runs on, the whiteboard it shares with the
// user, the files it keeps and its details, which are the bot's own for the
// main thread.
export default function About() {
  const { thread: threadId } = useLocalSearchParams<{ thread: string }>();
  const { chat, host, callHold } = useChat(threadId);
  const bot = useBot();
  const detail = useThreadDetail(threadId);
  const failure = useFailure(threadKey(threadId));
  const [picked, setPicked] = useState<Tab>("computer");
  const focused = useIsFocused();
  const { top } = useSafeAreaInsets();
  // One running where the phone doesn't reach, as in Multibot Cloud, has no
  // computer to show.
  const shown = tabs.filter(([value]) => host || value !== "computer");
  const tab = shown.some(([value]) => value === picked) ? picked : shown[0]![0];
  const working = chat?.thread.working;
  const doing =
    working && working !== thinking ? working : host && `On ${host.name}`;

  return (
    <View style={{ backgroundColor: colors.background, flex: 1 }}>
      {chat ? (
        <ScrollView
          contentContainerStyle={{
            gap: 22,
            paddingBottom: 48,
            paddingTop: top + 58,
          }}
          contentInsetAdjustmentBehavior="never"
          keyboardDismissMode="interactive"
        >
          <View style={{ alignItems: "center", gap: 6, paddingHorizontal: 16 }}>
            <ChatAvatar chat={chat} size={128} />
            <Text
              selectable
              style={{
                color: colors.label,
                fontSize: 32,
                fontWeight: "700",
                textAlign: "center",
              }}
            >
              {chat.title}
            </Text>
            {doing ? (
              <Text style={{ color: colors.secondary, fontSize: 15 }}>
                {doing}
              </Text>
            ) : null}
            <View style={{ paddingTop: 12 }}>
              <GlassButton
                hold={callHold}
                icon="phone.fill"
                label={`Call ${chat.bot.name}`}
                onPress={() => router.push(`/threads/${threadId}/call`)}
                size={56}
              />
            </View>
          </View>
          <View
            style={{
              flexDirection: "row",
              justifyContent: "center",
              paddingHorizontal: 12,
            }}
          >
            {shown.map(([value, label]) => (
              <Pressable
                accessibilityState={{ selected: tab === value }}
                key={value}
                onPress={() => setPicked(value)}
                style={{ paddingHorizontal: 11, paddingVertical: 6 }}
              >
                <Text
                  style={{
                    color: tab === value ? colors.label : colors.secondary,
                    fontSize: 17,
                    fontWeight: tab === value ? "600" : "400",
                  }}
                >
                  {label}
                </Text>
              </Pressable>
            ))}
          </View>
          <View style={{ gap: 22, paddingHorizontal: 16 }}>
            {!detail && chat.hold ? (
              <Note>{chat.hold}</Note>
            ) : !detail && failure ? (
              <Failure
                title="Couldn't load thread details"
                message={failure}
                onRetry={() => store.refresh(threadKey(threadId))}
              />
            ) : detail === null ? (
              <Note>This thread is no longer available.</Note>
            ) : !detail ? (
              <ActivityIndicator />
            ) : tab === "computer" && host ? (
              <ComputerTab detail={detail} host={host} shown={focused} />
            ) : tab === "whiteboard" ? (
              <WhiteboardTab {...chat} />
            ) : tab === "library" ? (
              <LibraryTab detail={detail} id={threadId} />
            ) : chat.kind === "main" && bot ? (
              <MainDetails bot={bot} detail={detail} host={host} />
            ) : (
              <ThreadDetails chat={chat} detail={detail} host={host} />
            )}
          </View>
        </ScrollView>
      ) : null}
      <TopBar />
    </View>
  );
}
