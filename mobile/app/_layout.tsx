import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { PlatformColor, useColorScheme } from "react-native";
import { GestureHandlerRootView } from "react-native-gesture-handler";
import { KeyboardProvider } from "react-native-keyboard-controller";

export default function Layout() {
  const dark = useColorScheme() === "dark";
  return (
    <GestureHandlerRootView style={{ flex: 1 }}>
      <KeyboardProvider>
        <ThemeProvider value={dark ? DarkTheme : DefaultTheme}>
          <Stack
            screenOptions={{
              contentStyle: {
                backgroundColor: PlatformColor("systemBackground"),
              },
              headerBackButtonDisplayMode: "minimal",
            }}
          >
            <Stack.Screen
              name="index"
              options={{ headerTransparent: true, title: "" }}
            />
            <Stack.Screen
              name="computers"
              options={{
                presentation: "formSheet",
                sheetAllowedDetents: [0.6, 1],
                sheetGrabberVisible: true,
                title: "Computers",
              }}
            />
            <Stack.Screen
              name="threads/[thread]/index"
              options={{ headerShown: false }}
            />
            <Stack.Screen
              name="threads/[thread]/about"
              options={{ headerShown: false }}
            />
            <Stack.Screen
              name="threads/[thread]/icon"
              options={{
                presentation: "formSheet",
                sheetAllowedDetents: [0.6, 1],
                sheetGrabberVisible: true,
                title: "Change Thread Icon",
              }}
            />
            <Stack.Screen
              name="threads/[thread]/routines/[routine]"
              options={{ headerShown: false }}
            />
            <Stack.Screen
              name="threads/[thread]/call"
              options={{ headerShown: false, presentation: "fullScreenModal" }}
            />
          </Stack>
        </ThemeProvider>
      </KeyboardProvider>
    </GestureHandlerRootView>
  );
}
