import { GlassView, isLiquidGlassAvailable } from "expo-glass-effect";
import { Image } from "expo-image";
import type { ReactNode } from "react";
import {
  Alert,
  PlatformColor,
  Pressable,
  Text,
  View,
  type ColorValue,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import type { SFSymbol } from "sf-symbols-typescript";

export const colors = {
  label: PlatformColor("label"),
  secondary: PlatformColor("secondaryLabel"),
  tertiary: PlatformColor("tertiaryLabel"),
  separator: PlatformColor("separator"),
  background: PlatformColor("systemBackground"),
  grouped: PlatformColor("secondarySystemBackground"),
  fill: PlatformColor("systemGray5"),
  blue: PlatformColor("systemBlue"),
  red: PlatformColor("systemRed"),
  green: PlatformColor("systemGreen"),
};

export const Icon = ({
  name,
  size = 20,
  color = colors.label,
  weight,
}: {
  name: SFSymbol;
  size?: number;
  color?: ColorValue;
  weight?: "500" | "600";
}) => (
  <Image
    source={`sf:${name}`}
    style={{ fontWeight: weight, height: size, width: size }}
    tintColor={color as string}
  />
);

const glass = isLiquidGlassAvailable();

// Liquid glass where the system has it, else a plain raised surface.
export const Glass = ({
  children,
  style,
}: {
  children: ReactNode;
  style?: StyleProp<ViewStyle>;
}) =>
  glass ? (
    <GlassView isInteractive style={style}>
      {children}
    </GlassView>
  ) : (
    <View
      style={[
        {
          backgroundColor: colors.background,
          boxShadow: "0 2px 12px rgba(0, 0, 0, 0.12)",
        },
        style,
      ]}
    >
      {children}
    </View>
  );

// A round glass button with a symbol, as the system's bars have them.
export const GlassButton = ({
  hold,
  icon,
  label,
  onPress,
  size = 44,
}: {
  hold?: string | null;
  icon: SFSymbol;
  label: string;
  onPress: () => void;
  size?: number;
}) => (
  <Pressable
    accessibilityLabel={label}
    accessibilityHint={hold ?? undefined}
    accessibilityState={{ disabled: Boolean(hold) }}
    hitSlop={6}
    onPress={() => (hold ? Alert.alert(label, hold) : onPress())}
  >
    <Glass
      style={{
        alignItems: "center",
        borderRadius: size / 2,
        height: size,
        justifyContent: "center",
        width: size,
      }}
    >
      <Icon
        color={hold ? colors.tertiary : undefined}
        name={icon}
        size={size * 0.42}
        weight="500"
      />
    </Glass>
  </Pressable>
);

// Rows grouped on a rounded surface, as Settings shows them.
export const Group = ({ children }: { children: ReactNode }) => (
  <View
    style={{
      backgroundColor: colors.grouped,
      borderCurve: "continuous",
      borderRadius: 26,
      overflow: "hidden",
    }}
  >
    {children}
  </View>
);

// Something keeps one with a `hold` from being pressed: it says what instead.
export const Row = ({
  children,
  first = false,
  hold,
  label,
  onPress,
}: {
  children: ReactNode;
  first?: boolean;
  hold?: string | null;
  label?: string;
  onPress?: () => void;
}) => {
  const content = (
    <View
      style={{
        alignItems: "center",
        flexDirection: "row",
        gap: 12,
        minHeight: 52,
        paddingHorizontal: 20,
        paddingVertical: 12,
      }}
    >
      {children}
    </View>
  );
  return (
    <View>
      {first ? null : (
        <View
          style={{
            backgroundColor: colors.separator,
            height: 0.5,
            marginHorizontal: 20,
          }}
        />
      )}
      {onPress ? (
        <Pressable
          accessibilityHint={hold ?? undefined}
          accessibilityLabel={label}
          accessibilityState={{ disabled: Boolean(hold) }}
          onPress={() => (hold ? Alert.alert(label ?? "", hold) : onPress())}
          style={({ pressed }) => ({
            backgroundColor: pressed ? colors.fill : "transparent",
            opacity: hold ? 0.4 : 1,
          })}
        >
          {content}
        </Pressable>
      ) : (
        content
      )}
    </View>
  );
};

export const Note = ({
  children,
  color = colors.secondary,
}: {
  children: ReactNode;
  color?: ColorValue;
}) => (
  <Text
    selectable
    style={{ color, fontSize: 15, lineHeight: 20, paddingHorizontal: 20 }}
  >
    {children}
  </Text>
);
