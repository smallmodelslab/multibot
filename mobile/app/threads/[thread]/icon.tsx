import { router, useLocalSearchParams } from "expo-router";
import { Pressable, ScrollView, View } from "react-native";

import { iconNames, icons } from "../../../../src/shared/icons";
import { pickIcon } from "../../../src/actions";
import { iconHold, useChat } from "../../../src/data";
import { colors, Icon, Note } from "../../../src/ui";

const columns = 6;

// Every icon a thread comes with, for the user to pick one.
export default function PickIcon() {
  const { thread: threadId } = useLocalSearchParams<{ thread: string }>();
  const { chat, host } = useChat(threadId);
  if (!chat) return null;
  const { thread } = chat;
  const hold = iconHold(host);
  return (
    <ScrollView
      contentContainerStyle={{ gap: 12, padding: 16 }}
      contentInsetAdjustmentBehavior="automatic"
    >
      {hold ? <Note>{hold}</Note> : null}
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          opacity: hold ? 0.4 : 1,
        }}
      >
        {iconNames.map((name) => (
          <Pressable
            accessibilityHint={hold ?? undefined}
            accessibilityLabel={name.replaceAll("-", " ")}
            accessibilityState={{ selected: name === thread.icon }}
            disabled={Boolean(hold)}
            key={name}
            onPress={() => {
              pickIcon(thread, name);
              router.back();
            }}
            style={({ pressed }) => ({
              alignItems: "center",
              backgroundColor:
                pressed || name === thread.icon ? colors.fill : "transparent",
              borderCurve: "continuous",
              borderRadius: 16,
              height: 56,
              justifyContent: "center",
              width: `${100 / columns}%`,
            })}
          >
            <Icon name={icons[name]} size={26} />
          </Pressable>
        ))}
      </View>
    </ScrollView>
  );
}
