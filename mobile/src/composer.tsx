import { Image } from "expo-image";
import { useState } from "react";
import {
  ActionSheetIOS,
  Pressable,
  ScrollView,
  Text,
  TextInput,
  View,
} from "react-native";

import { previewOf } from "../../src/shared/preview";
import {
  uploadLimits,
  type Message,
  type Upload,
} from "@wrkrsh/multibots-runtime";
import { showError } from "./actions";
import { call, store, threadKey, type Chat } from "./data";
import { pickFiles, pickPhotos } from "./files";
import { colors, Glass, GlassButton, Icon } from "./ui";

const Pending = ({
  onRemove,
  upload,
}: {
  onRemove: () => void;
  upload: Upload;
}) => (
  <View>
    {upload.type.startsWith("image/") ? (
      <Image
        source={`data:${upload.type};base64,${upload.data}`}
        style={{ borderRadius: 12, height: 64, width: 64 }}
      />
    ) : (
      <View
        style={{
          alignItems: "center",
          backgroundColor: colors.fill,
          borderRadius: 12,
          gap: 4,
          height: 64,
          justifyContent: "center",
          padding: 6,
          width: 64,
        }}
      >
        <Icon name="doc" size={20} />
        <Text numberOfLines={1} style={{ color: colors.label, fontSize: 10 }}>
          {upload.name}
        </Text>
      </View>
    )}
    <Pressable
      accessibilityLabel={`Remove ${upload.name}`}
      hitSlop={8}
      onPress={onRemove}
      style={{ position: "absolute", right: -6, top: -6 }}
    >
      <Icon color={colors.secondary} name="xmark.circle.fill" size={20} />
    </Pressable>
  </View>
);

// What the user sends in a thread: text, files and photos, maybe in reply to
// one of its messages. While the bot works there and nothing is written, it
// stops it.
export const Composer = ({
  chat: { bot, hold, thread },
  color,
  onReply,
  replyTo,
}: {
  chat: Pick<Chat, "bot" | "hold" | "thread">;
  color: string;
  onReply: (message: Message | null) => void;
  replyTo: Message | null;
}) => {
  const [text, setText] = useState("");
  const [uploads, setUploads] = useState<Upload[]>([]);
  const [attaching, setAttaching] = useState(false);
  const [sending, setSending] = useState(false);
  const [unsent, setUnsent] = useState<
    { text: string; uploads: Upload[]; replyTo: Message | null }[]
  >([]);
  const hasDraft = Boolean(text.trim() || uploads.length);
  const ready = hasDraft && !attaching && !sending && !hold;
  const room = uploadLimits.count - uploads.length;
  const loading = attaching ? "Your files are still being attached." : null;

  const attach = () =>
    ActionSheetIOS.showActionSheetWithOptions(
      { cancelButtonIndex: 2, options: ["Photos", "Files", "Cancel"] },
      (index) => {
        if (index > 1) return;
        // What they pick belongs to this draft, so it waits to be sent.
        setAttaching(true);
        (index === 0 ? pickPhotos(room) : pickFiles())
          .then((picked) => {
            if (picked.length > room)
              showError(
                new Error(
                  `A message carries at most ${uploadLimits.count} files.`,
                ),
              );
            setUploads((current) =>
              [...current, ...picked].slice(0, uploadLimits.count),
            );
          })
          .catch(showError)
          .finally(() => setAttaching(false));
      },
    );

  // Let them start the next message. A failed one can be restored with
  // its own files and quote without overwriting the new draft.
  const send = () => {
    if (!ready) return;
    const draft = { text: text.trim(), uploads, replyTo };
    setText("");
    setUploads([]);
    onReply(null);
    setSending(true);
    call({
      text: draft.text,
      threadId: thread.id,
      type: "thread.send",
      uploads: draft.uploads,
      ...(replyTo && { replyTo: replyTo.id }),
    })
      .then(
        (message) =>
          store.patch<{ messages: Message[] } | null>(
            threadKey(thread.id),
            (detail) =>
              detail && !detail.messages.some((each) => each.id === message.id)
                ? { ...detail, messages: [...detail.messages, message] }
                : detail,
          ),
        (error: unknown) => {
          setUnsent((items) => [...items, draft]);
          showError(error);
        },
      )
      .finally(() => setSending(false));
  };

  return (
    <View
      style={{
        alignItems: "flex-end",
        flexDirection: "row",
        gap: 10,
        paddingHorizontal: 16,
        paddingTop: 8,
      }}
    >
      <GlassButton
        hold={
          loading ??
          (room <= 0
            ? `You’ve attached ${uploadLimits.count} files. Remove one to attach another.`
            : null)
        }
        icon="plus"
        label="Attach"
        onPress={attach}
      />
      <Glass
        style={{
          borderCurve: "continuous",
          borderRadius: 22,
          flex: 1,
          minHeight: 44,
        }}
      >
        {unsent.length ? (
          <Pressable
            accessibilityHint={loading ?? undefined}
            accessibilityRole="button"
            disabled={attaching}
            onPress={() => {
              const draft = unsent[0]!;
              const next = unsent.slice(1);
              if (text || uploads.length || replyTo)
                next.push({ text, uploads, replyTo });
              setUnsent(next);
              setText(draft.text);
              setUploads(draft.uploads);
              onReply(draft.replyTo);
            }}
            style={{ paddingHorizontal: 16, paddingTop: 10 }}
          >
            <Text
              style={{
                color: attaching ? colors.tertiary : colors.blue,
                fontSize: 15,
              }}
            >
              Restore unsent message
            </Text>
          </Pressable>
        ) : null}
        {replyTo ? (
          <View
            style={{
              alignItems: "center",
              flexDirection: "row",
              gap: 8,
              paddingHorizontal: 16,
              paddingTop: 10,
            }}
          >
            <Text
              numberOfLines={1}
              style={{ color: colors.secondary, flex: 1, fontSize: 14 }}
            >
              Replying to {previewOf(replyTo.text)}
            </Text>
            <Pressable
              accessibilityLabel="Stop replying"
              hitSlop={8}
              onPress={() => onReply(null)}
            >
              <Icon color={colors.secondary} name="xmark" size={14} />
            </Pressable>
          </View>
        ) : null}
        {uploads.length ? (
          <ScrollView
            contentContainerStyle={{ gap: 10, padding: 12 }}
            horizontal
            showsHorizontalScrollIndicator={false}
          >
            {uploads.map((upload, index) => (
              <Pending
                key={`${upload.name}-${index}`}
                onRemove={() =>
                  setUploads((current) =>
                    current.filter((_, at) => at !== index),
                  )
                }
                upload={upload}
              />
            ))}
          </ScrollView>
        ) : null}
        <View style={{ alignItems: "flex-end", flexDirection: "row" }}>
          <TextInput
            multiline
            onChangeText={setText}
            placeholder="Message"
            placeholderTextColor={colors.tertiary}
            style={{
              color: colors.label,
              flex: 1,
              fontSize: 17,
              maxHeight: 140,
              paddingBottom: 11,
              paddingLeft: 16,
              paddingRight: 8,
              paddingTop: 11,
            }}
            value={text}
          />
          {hasDraft ? (
            <Pressable
              accessibilityHint={hold ?? loading ?? undefined}
              accessibilityLabel="Send"
              disabled={!ready}
              onPress={send}
              style={{ padding: 6 }}
            >
              <Icon
                color={ready ? color : colors.tertiary}
                name="arrow.up.circle.fill"
                size={32}
              />
            </Pressable>
          ) : thread.working && !text && !sending ? (
            <Pressable
              accessibilityHint={hold ?? undefined}
              accessibilityLabel={`Stop ${bot.name}`}
              disabled={Boolean(hold)}
              onPress={() =>
                call({ threadId: thread.id, type: "thread.stop" }).catch(
                  showError,
                )
              }
              style={{ padding: 6 }}
            >
              <Icon
                color={hold ? colors.tertiary : colors.label}
                name="stop.circle.fill"
                size={32}
              />
            </Pressable>
          ) : null}
        </View>
      </Glass>
    </View>
  );
};
