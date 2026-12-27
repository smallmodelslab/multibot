//! What the app hears, says and watches live: voice chats with a thread,
//! dictation, voice memos, and other computers' screens. The runtime's
//! commands go through the app's own connection to it (`Runtime`).

mod audio;
mod clip;
mod dictation;
mod hearing;
mod memo;
mod opus;
mod rtc;
mod screen;
mod sound;
#[cfg(test)]
mod tests;
mod voice_chat;

use std::sync::Arc;

use anyhow::Result;
use futures::{channel::oneshot, future::BoxFuture};
use gpui::BackgroundExecutor;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub use audio::{Device, Devices, Picked};
pub use dictation::{Dictation, DictationEvent};
pub use memo::{MemoPlayer, MemoProblem, Playing, Recording};
pub use screen::{Screen, Showing};
pub use voice_chat::{VoiceChat, VoiceChatEvent, VoiceKind};

/// The app's connection to its runtime, which answers its methods (`Runtime`
/// in the runtime's protocol.ts). Its answers are awaited on any thread.
pub trait Runtime: Send + Sync + 'static {
    fn ask(&self, method: &'static str, args: Value) -> BoxFuture<'static, Result<Value>>;
}

impl<F> Runtime for F
where
    F: Fn(&'static str, Value) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
{
    fn ask(&self, method: &'static str, args: Value) -> BoxFuture<'static, Result<Value>> {
        self(method, args)
    }
}

/// Something begun at a server, such as a call, which ends there once this is
/// dropped.
struct Begun {
    runtime: Arc<dyn Runtime>,
    executor: BackgroundExecutor,
    end: &'static str,
    /// What `end` takes.
    args: Value,
}

impl Begun {
    /// Begins it with `begin`, whose answer names it as `name`, and gives the
    /// answer too. No longer waited for, it ends once it has begun.
    fn begin(
        runtime: Arc<dyn Runtime>,
        executor: BackgroundExecutor,
        (begin, args): (&'static str, Value),
        name: &'static str,
        (end, mut end_args): (&'static str, Value),
    ) -> impl Future<Output = Result<(Self, Value)>> + use<> {
        let (tell, begun) = oneshot::channel();
        let asked = runtime.ask(begin, args);
        let ending = executor.clone();
        executor
            .spawn(async move {
                let _ = tell.send(asked.await.map(|answer| {
                    end_args[name] = answer[name].clone();
                    (
                        Self {
                            runtime,
                            executor: ending,
                            end,
                            args: end_args,
                        },
                        answer,
                    )
                }));
            })
            .detach();
        async { begun.await? }
    }

    /// Ends it, before the app is gone and couldn't.
    fn end(&self) -> BoxFuture<'static, Result<Value>> {
        self.runtime.ask(self.end, self.args.clone())
    }
}

impl Drop for Begun {
    fn drop(&mut self) {
        self.executor.spawn(self.end()).detach();
    }
}

/// Asks for one method, and reads its answer.
fn ask<T: DeserializeOwned>(
    runtime: &Arc<dyn Runtime>,
    method: &'static str,
    args: Value,
) -> impl Future<Output = Result<T>> + Send + use<T> {
    let answer = runtime.ask(method, args);
    async move { Ok(serde_json::from_value(answer.await?)?) }
}

/// Asks for a command of the voice feature's, about a thread.
fn ask_voice<T: DeserializeOwned>(
    runtime: &Arc<dyn Runtime>,
    thread: &str,
    name: &str,
    input: Value,
) -> impl Future<Output = Result<T>> + Send + use<T> {
    let args = json!({ "feature": "voice", "name": name, "threadId": thread, "input": input });
    ask(runtime, "feature", args)
}
