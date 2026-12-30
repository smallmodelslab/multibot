import { useColorScheme, View } from "react-native";
import { SvgXml } from "react-native-svg";

import { renderAvatar } from "../../src/avatars/artwork";
import { samplePose } from "../../src/avatars/motion";
import {
  draftsWaiting,
  type Bot,
  type Thread,
} from "@wrkrsh/multibots-runtime";
import { doingIn, iconOf, type Chat } from "./data";
import { colors, Icon } from "./ui";

const rest = samplePose(0);

// What a thread is at, at the foot of its face: a green dot while it works, or
// an amber one while something it asked of the user waits for them.
const Status = ({
  inset,
  size,
  thread,
}: {
  inset: number;
  size: number;
  thread: Thread;
}) => {
  const { drafts, working } = thread;
  // What only the dot says is said to who can't see it.
  const says = drafts
    ? draftsWaiting(drafts)
    : (!doingIn(thread) && working) || undefined;
  const dot = Math.max(6, Math.round(size * 0.24) - 4);
  return drafts || working ? (
    <View
      accessibilityLabel={says}
      accessible={Boolean(says)}
      style={{
        backgroundColor: colors.background,
        borderRadius: size,
        bottom: inset,
        padding: 2,
        position: "absolute",
        right: inset,
      }}
    >
      <View
        style={{
          backgroundColor: drafts ? "#FF9F0A" : "#34C759",
          borderRadius: dot / 2,
          height: dot,
          width: dot,
        }}
      />
    </View>
  ) : null;
};

// A bot's squircle face as the desktop draws it, at rest.
export const BotAvatar = ({
  bot: { accessories, hue },
  size,
}: {
  bot: Pick<Bot, "accessories" | "hue">;
  size: number;
}) => (
  <SvgXml
    height={size}
    width={size}
    xml={renderAvatar({ ...accessories, hue }, rest)}
  />
);

// Who a conversation is with, as Messages has a contact's picture: the bot's
// face, or for one of its threads the icon it has, with what it is at.
export const ChatAvatar = ({
  chat: { bot, kind, thread },
  size,
}: {
  chat: Chat;
  size: number;
}) => {
  const dark = useColorScheme() === "dark";
  return (
    <View style={{ height: size, width: size, zIndex: 1 }}>
      {kind === "thread" ? (
        <View
          accessibilityElementsHidden
          style={{
            alignItems: "center",
            backgroundImage: `linear-gradient(to bottom, ${dark ? "#58546A, #30264A" : "#A7C0DF, #757DB8"})`,
            borderRadius: size / 2,
            height: size,
            justifyContent: "center",
            width: size,
          }}
        >
          <Icon
            color="white"
            name={iconOf(thread)}
            size={size * 0.5}
            weight="600"
          />
        </View>
      ) : (
        <BotAvatar bot={bot} size={size} />
      )}
      <Status
        inset={kind === "thread" ? 0 : size * 0.08}
        size={size}
        thread={thread}
      />
    </View>
  );
};
