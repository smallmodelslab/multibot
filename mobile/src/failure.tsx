import { useState } from "react";
import { Pressable, Text, View } from "react-native";

import { useCopy } from "./actions";
import { colors, Note } from "./ui";

// What failed, to select or copy whole, and trying again.
export const Failure = ({
  title,
  message,
  onRetry,
}: {
  title: string;
  message: string;
  onRetry: () => Promise<unknown>;
}) => {
  const { copied, copy } = useCopy(message);
  const [retrying, setRetrying] = useState(false);
  const action = (pressed: boolean, disabled = false) =>
    ({
      color: disabled ? colors.secondary : colors.blue,
      fontSize: 17,
      fontWeight: "600",
      opacity: pressed ? 0.4 : 1,
    }) as const;
  return (
    <View style={{ alignItems: "center", gap: 14 }}>
      <Text style={{ color: colors.label, fontSize: 17, fontWeight: "600" }}>
        {title}
      </Text>
      <Note>{message}</Note>
      <View style={{ flexDirection: "row", gap: 28 }}>
        <Pressable hitSlop={8} onPress={copy}>
          {({ pressed }) => (
            <Text style={action(pressed)}>{copied ? "Copied" : "Copy"}</Text>
          )}
        </Pressable>
        <Pressable
          disabled={retrying}
          hitSlop={8}
          onPress={() => {
            setRetrying(true);
            void onRetry().finally(() => setRetrying(false));
          }}
        >
          {({ pressed }) => (
            <Text style={action(pressed, retrying)}>Try again</Text>
          )}
        </Pressable>
      </View>
    </View>
  );
};
