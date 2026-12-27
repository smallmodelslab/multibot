//! A voice chat and another computer's screen without either: both go over
//! WebRTC, or the runtime's commands, to a stand-in on this computer.
//!
//! `loop` alone only shows the screen. `loop chatgpt` also says back what the
//! microphone hears, over WebRTC, and `loop own` does as a bot on the user's
//! own models. What happens is printed.

mod far;

use std::{
    env,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use futures::{
    FutureExt as _, StreamExt as _,
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
    lock::Mutex,
};
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TaskExt as _, Window, WindowBounds, WindowOptions, black, div, px, size, white,
};
use gpui_component::{Disableable as _, Theme, ThemeMode, button::Button};
use multibot_live::{Picked, Runtime, Screen, Showing, VoiceChat, VoiceChatEvent, VoiceKind};
use serde_json::{Value, json};

/// Stands in for the runtime, and all beyond it.
struct StandIn {
    /// What the user said, for the bot to say back.
    hear: UnboundedSender<String>,
    heard: Mutex<UnboundedReceiver<String>>,
}

impl StandIn {
    fn runtime() -> Arc<dyn Runtime> {
        let (hear, heard) = unbounded();
        let this = Arc::new(Self {
            hear,
            heard: Mutex::new(heard),
        });
        Arc::new(move |method, args| this.clone().answer(method, args).boxed())
    }

    async fn answer(self: Arc<Self>, method: &'static str, args: Value) -> Result<Value> {
        let text = |name: &str| args[name].as_str().unwrap_or_default();
        Ok(match method {
            "screen.view" => {
                let (tell, told) = mpsc::channel::<Value>();
                thread::spawn(move || {
                    for asked in told {
                        println!("asked of the screen: {asked}");
                    }
                });
                json!({ "session": "session", "sdp": far::screen(text("sdp"), tell)? })
            }
            "voice.start" => {
                let offer = args["sdp"].as_str();
                let answer = offer.map(|offer| far::parrot(offer, Duration::from_secs(1)));
                json!({ "callId": "call", "sdp": answer.transpose()? })
            }
            "voice.hear" => {
                self.hear.unbounded_send(text("audio").to_owned())?;
                Value::Null
            }
            "voice.listen" => {
                let audio = self.heard.lock().await.next().await;
                json!({ "clip": { "audio": audio, "type": "audio/wav" }, "ended": false })
            }
            "feature" | "screen.close" | "voice.stop" => Value::Null,
            _ => bail!("Nothing answers {method}."),
        })
    }
}

struct Loop {
    screen: Entity<Screen>,
    voice: Option<Entity<VoiceChat>>,
}

impl Loop {
    fn new(kind: Option<VoiceKind>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let runtime = StandIn::runtime();
        let screen = cx.new(|cx| Screen::new(runtime.clone(), "host", Showing::Large, window, cx));
        let voice = kind.map(|kind| {
            let picked = Picked::default();
            let voice = cx.new(|cx| VoiceChat::start(runtime, "thread", kind, picked, cx));
            cx.observe(&voice, |_, voice, cx| {
                let voice = voice.read(cx);
                println!(
                    "live: {}, user speaking: {}, bot speaking: {}",
                    voice.live(),
                    voice.user_speaking(),
                    voice.bot_speaking()
                );
                cx.notify();
            })
            .detach();
            cx.subscribe(&voice, |this, _, event, cx| {
                match event {
                    VoiceChatEvent::Problem(problem) => println!("{problem}"),
                    VoiceChatEvent::Ended => this.voice = None,
                }
                cx.notify();
            })
            .detach();
            voice
        });
        Self { screen, voice }
    }
}

impl Render for Loop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let taken = self.screen.read(cx).taken();
        let screen = self.screen.clone();
        let take = Button::new("take")
            .label("Take over")
            .disabled(taken)
            .on_click(move |_, window, cx| {
                screen.update(cx, |screen, cx| {
                    screen.take(cfg!(target_os = "macos"), window, cx)
                })
            });
        let voice = self.voice.as_ref().map(|voice| {
            let muted = voice.read(cx).muted();
            let (mute, hang_up) = (voice.clone(), voice.clone());
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("mute")
                        .label(if muted { "Unmute" } else { "Mute" })
                        .on_click(move |_, _, cx| {
                            mute.update(cx, |voice, cx| voice.mute(!muted, cx))
                        }),
                )
                .child(
                    Button::new("hang-up")
                        .label("Hang up")
                        .on_click(move |_, _, cx| hang_up.update(cx, VoiceChat::hang_up)),
                )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(black())
            .text_color(white())
            .child(div().flex_1().min_h_0().child(self.screen.clone()))
            .child(div().flex().gap_2().child(take).children(voice))
    }
}

fn main() {
    let kind = match env::args().nth(1).as_deref() {
        Some("chatgpt") => Some(VoiceKind::ChatGpt),
        Some("own") => Some(VoiceKind::Own),
        _ => None,
    };
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(960.), px(620.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Loop::new(kind, window, cx));
            cx.new(|cx| gpui_component::Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
