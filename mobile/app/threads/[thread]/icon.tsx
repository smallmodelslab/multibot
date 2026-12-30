import { router, useLocalSearchParams } from "expo-router";
import { Pressable, ScrollView, View } from "react-native";

import { iconNames, icons } from "../../../../src/shared/icons";
import { updateThread } from "../../../src/actions";
import { useChat } from "../../../src/data";
import { colors, Icon } from "../../../src/ui";

const columns = 6;

// Every icon a thread comes with, for the user to pick one.
export default function PickIcon() {
  const { thread: threadId } = useLocalSearchParams<{ thread: string }>();
  const { chat } = useChat(threadId);
  if (!chat) return null;
  const { thread } = chat;
  return (
    <ScrollView
      contentContainerStyle={{ padding: 16 }}
      contentInsetAdjustmentBehavior="automatic"
    >
      <View style={{ flexDirection: "row", flexWrap: "wrap" }}>
        {iconNames.map((name) => (
          <Pressable
            accessibilityLabel={name.replaceAll("-", " ")}
            accessibilityState={{ selected: name === thread.icon }}
            key={name}
            onPress={() => {
              updateThread(thread, { icon: name });
              router.back();
            }}
            style={({ pressed }) => ({
              alignItems: "center",
              aspectRatio: 1,
              backgroundColor:
                pressed || name === thread.icon ? colors.fill : "transparent",
              borderCurve: "continuous",
              borderRadius: 16,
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
