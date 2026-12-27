import { PlatformColor, View } from "react-native";
import { SvgXml } from "react-native-svg";

import { renderAvatar } from "../../src/features/avatars/artwork";
import { samplePose } from "../../src/features/avatars/motion";
import type { Bot, Thread } from "@wrkrsh/multibots-runtime";

const rest = samplePose(0);

// What a thread is at: a green dot while it works, or an amber one while
// something it asked of the user waits for them.
export const StatusDot = ({
  size,
  thread: { drafts, working },
}: {
  size: number;
  thread: Pick<Thread, "drafts" | "working">;
}) =>
  drafts || working ? (
    <View
      style={{
        backgroundColor: drafts ? "#FF9F0A" : "#34C759",
        borderRadius: size / 2,
        height: size,
        width: size,
      }}
    />
  ) : null;

// A bot's squircle face as the desktop draws it, at rest, with the dot of the
// thread it is shown for.
export const BotAvatar = ({
  bot: { accessories, hue },
  size,
  thread,
}: {
  bot: Pick<Bot, "accessories" | "hue">;
  size: number;
  thread?: Pick<Thread, "drafts" | "working">;
}) => (
  <View style={{ height: size, width: size }}>
    <SvgXml
      height={size}
      width={size}
      xml={renderAvatar({ ...accessories, hue }, rest)}
    />
    {thread?.drafts || thread?.working ? (
      <View
        style={{
          backgroundColor: PlatformColor("systemBackground"),
          borderRadius: size,
          bottom: size * 0.1,
          padding: 2,
          position: "absolute",
          right: size * 0.06,
        }}
      >
        <StatusDot
          size={Math.max(6, Math.round(size * 0.24) - 4)}
          thread={thread}
        />
      </View>
    ) : null}
  </View>
);
