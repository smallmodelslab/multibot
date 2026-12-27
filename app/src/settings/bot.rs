//! What the user sets of the bot itself, for every thread: its name, how it
//! should work, its look and its voice.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use multibot_client::protocol::{Accessories, Bot, HostVoice, Threads, VoiceSettings, command};
use multibot_live::Devices;
use serde_json::{Value, json};

use super::parts::{pick, stands};
use crate::{
    avatar::Avatar,
    details::look::{GLASSES, HATS, colors},
    kept::{keep, kept},
    store::{self, Key},
    theme::{ActivePalette as _, DISPLAY},
    ui::{boxed, row, section, strong},
};

const LONGEST_NAME: usize = 60;

/// ChatGPT's voices (`src/shared/voice.ts`).
const VOICES: [&str; 25] = [
    "arbor", "aube", "breeze", "bubbie", "cove", "ember", "haetsal", "hanul", "himari", "juniper",
    "leher", "maple", "miko", "neer", "porto", "rindo", "rio", "rivage", "selva", "sol", "sonna",
    "spruce", "tinta", "vale", "viola",
];
const SPEEDS: [(&str, &str); 2] = [("normal", "Normal"), ("slow", "Slow")];
const LANGUAGES: [&str; 26] = [
    "English",
    "Arabic",
    "Bengali",
    "Catalan",
    "Chinese (Mandarin)",
    "Danish",
    "Dutch",
    "Finnish",
    "French",
    "German",
    "Hindi",
    "Hungarian",
    "Indonesian",
    "Italian",
    "Japanese",
    "Korean",
    "Polish",
    "Portuguese (Brazil)",
    "Portuguese (Portugal)",
    "Russian",
    "Spanish (Mexico)",
    "Spanish (Spain)",
    "Swedish",
    "Thai",
    "Turkish",
    "Vietnamese",
];

pub struct BotSettings {
    name: Entity<InputState>,
    instructions: Entity<TextareaState>,
    devices: Entity<Devices>,
    /// Both as the servers have them, which what the user writes is told from.
    saved: (String, String),
    _subscriptions: Vec<Subscription>,
}

/// Changes the bot at once, while the servers keep it.
fn change(change: Value, ahead: impl FnOnce(&mut Bot), cx: &mut App) {
    store::patch::<Threads>(&Key::Threads, cx, |threads| ahead(&mut threads.bot));
    store::send(command("bot.update", change), Some(Key::Threads), cx);
}

fn wear(accessories: Accessories, cx: &mut App) {
    change(
        json!({ "accessories": accessories }),
        |bot| bot.accessories = accessories,
        cx,
    );
}

fn speak(voice: VoiceSettings, cx: &mut App) {
    change(json!({ "voice": voice }), |bot| bot.voice = voice, cx);
}

fn options(all: &[(&'static str, &'static str)]) -> Vec<(String, SharedString)> {
    all.iter()
        .map(|(id, name)| ((*id).to_owned(), (*name).into()))
        .collect()
}

impl BotSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = store::threads(cx).map_or_else(Default::default, |threads| {
            (threads.bot.name.clone(), threads.bot.instructions.clone())
        });
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name")
                .validate(|name, _| name.chars().count() <= LONGEST_NAME)
                .default_value(saved.0.clone())
        });
        let instructions = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 16)
                .placeholder("How should it work, in every thread?")
                .default_value(saved.1.clone())
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&name, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.keep(cx);
                    // One left empty keeps the name it had.
                    if this.name.read(cx).value().trim().is_empty() {
                        let had = this.saved.0.clone();
                        this.name
                            .update(cx, |field, cx| field.set_value(had, window, cx));
                    }
                }
            }),
            cx.subscribe(&instructions, |this, _, event, cx| {
                if matches!(event, InputEvent::Blur) {
                    this.keep(cx);
                }
            }),
            cx.observe_in(&store::store(cx), window, |this, _, window, cx| {
                this.take(window, cx);
                cx.notify();
            }),
            // The page may close while one is still being written.
            cx.on_release(|this, cx| this.keep(cx)),
        ];
        let devices = cx.new(Devices::new);
        subscriptions.push(cx.observe(&devices, |_, _, cx| cx.notify()));
        Self {
            name,
            instructions,
            devices,
            saved,
            _subscriptions: subscriptions,
        }
    }

    /// Takes on what was changed elsewhere, but where the user is writing.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(threads) = store::threads(cx) else {
            return;
        };
        let bot = &threads.bot;
        if bot.name != self.saved.0 {
            if self.name.read(cx).value() == self.saved.0 {
                self.name.update(cx, |field, cx| {
                    field.set_value(bot.name.clone(), window, cx);
                });
            }
            self.saved.0.clone_from(&bot.name);
        }
        if bot.instructions != self.saved.1 {
            if self.instructions.read(cx).value() == self.saved.1 {
                self.instructions.update(cx, |field, cx| {
                    field.set_value(bot.instructions.clone(), window, cx);
                });
            }
            self.saved.1.clone_from(&bot.instructions);
        }
    }

    fn keep(&mut self, cx: &mut App) {
        let name = self.name.read(cx).value().trim().to_owned();
        if !name.is_empty() && name != self.saved.0 {
            self.saved.0.clone_from(&name);
            change(json!({ "name": name }), |bot| bot.name = name, cx);
        }
        let instructions = self.instructions.read(cx).value().to_string();
        if instructions != self.saved.1 {
            self.saved.1.clone_from(&instructions);
            change(
                json!({ "instructions": instructions }),
                |bot| bot.instructions = instructions,
                cx,
            );
        }
    }

    fn look(bot: &Bot, cx: &App) -> AnyElement {
        let worn = &bot.accessories;
        let hat = {
            let worn = worn.clone();
            pick(
                Button::new("hat"),
                "Hat",
                options(&HATS),
                &worn.hat.clone(),
                None,
                move |hat, _, cx| {
                    let glasses = worn.glasses.clone();
                    wear(Accessories { hat, glasses }, cx);
                },
            )
        };
        let glasses = {
            let worn = worn.clone();
            pick(
                Button::new("glasses"),
                "Glasses",
                options(&GLASSES),
                &worn.glasses.clone(),
                None,
                move |glasses, _, cx| {
                    let hat = worn.hat.clone();
                    wear(Accessories { hat, glasses }, cx);
                },
            )
        };
        section("Look")
            .child(
                boxed()
                    .child(
                        row(strong("Color")).child(div().w(px(276.)).mr(px(-5.)).child(colors(
                            bot.hue,
                            |hue, cx| change(json!({ "hue": hue }), |bot| bot.hue = hue, cx),
                            cx,
                        ))),
                    )
                    .child(row(strong("Hat")).child(hat))
                    .child(row(strong("Glasses")).child(glasses)),
            )
            .into_any_element()
    }

    /// Its voice is one of ChatGPT's, or of the speech server's where the main
    /// thread's server speaks on the user's own model, which may also keep that
    /// server's default.
    fn voice(&self, threads: &Threads, cx: &App) -> AnyElement {
        let bot = &threads.bot;
        let set = &bot.voice;
        let own = store::state(cx).and_then(|state| {
            let main = threads.threads.iter().find(|each| each.id == bot.main)?;
            match state.host(&main.server)?.voice.clone()? {
                HostVoice::Own { voices } => Some(voices),
                HostVoice::Chatgpt => None,
            }
        });
        let voice = {
            let set = set.clone();
            let button = Button::new("voice");
            if let Some(own) = own {
                let chosen = set.own_voice.clone().filter(|voice| own.contains(voice));
                let mut voices = vec![(None, "Default".into())];
                voices.extend(own.into_iter().map(|voice| {
                    let name = voice.clone().into();
                    (Some(voice), name)
                }));
                pick(
                    button,
                    "Voice",
                    voices,
                    &chosen,
                    None,
                    move |own_voice, _, cx| {
                        let set = set.clone();
                        speak(VoiceSettings { own_voice, ..set }, cx);
                    },
                )
            } else {
                let voices = VOICES.map(|voice| {
                    let (first, rest) = voice.split_at(1);
                    let name = format!("{}{rest}", first.to_uppercase());
                    (voice.to_owned(), name.into())
                });
                let chosen = set.voice.clone();
                pick(
                    button,
                    "Voice",
                    voices.into(),
                    &chosen,
                    None,
                    move |voice, _, cx| {
                        let set = set.clone();
                        speak(VoiceSettings { voice, ..set }, cx);
                    },
                )
            }
        };
        let speed = {
            let set = set.clone();
            pick(
                Button::new("speed"),
                "Speed",
                options(&SPEEDS),
                &set.speed.clone(),
                None,
                move |speed, _, cx| {
                    let set = set.clone();
                    speak(VoiceSettings { speed, ..set }, cx);
                },
            )
        };
        let language = {
            let set = set.clone();
            let mut languages = vec![(None, "Auto-detect".into())];
            languages.extend(LANGUAGES.map(|each| (Some(each.to_owned()), each.into())));
            pick(
                Button::new("language"),
                "Language",
                languages,
                &set.language.clone(),
                None,
                move |language, _, cx| {
                    let set = set.clone();
                    speak(VoiceSettings { language, ..set }, cx);
                },
            )
        };
        section("Voice")
            .child(
                boxed()
                    .child(row(strong("Voice")).child(voice))
                    .child(row(strong("Speed")).child(speed))
                    .child(row(strong("Language")).child(language))
                    .child(self.microphone(cx)),
            )
            .into_any_element()
    }

    /// The microphone voice chats and dictation listen with on this computer.
    fn microphone(&self, cx: &App) -> AnyElement {
        let connected = self.devices.read(cx).microphones.clone();
        let picked = kept(cx).microphone.clone();
        let away = picked.clone().filter(|picked| !connected.contains(picked));
        let note = match &away {
            Some(away) => format!("{} isn't connected, so the system's is used", away.name),
            None => "For voice chats and dictation".into(),
        };
        let mut microphones = vec![(None, "System default".into())];
        microphones.extend(connected.into_iter().chain(away).map(|each| {
            let name = each.name.clone().into();
            (Some(each), name)
        }));
        row(stands("Microphone", note, None, cx))
            .child(pick(
                Button::new("microphone"),
                "Microphone",
                microphones,
                &picked,
                None,
                |microphone, window, cx| {
                    keep(cx, |kept| kept.microphone = microphone);
                    window.refresh();
                },
            ))
            .into_any_element()
    }
}

impl Render for BotSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let Some(threads) = store::threads(cx) else {
            return div().into_any_element();
        };
        v_flex()
            .gap(px(28.))
            .child(
                v_flex()
                    .gap(px(16.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            // Its face starts where the boxes do.
                            .ml(px(-8.))
                            .child(Avatar::new("itself", &threads.bot, px(72.)))
                            .child(
                                Input::new(&self.name)
                                    .aria_label("Name")
                                    .appearance(false)
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(44.))
                                    .px(px(8.))
                                    .rounded(px(10.))
                                    .font_family(DISPLAY)
                                    .text_size(px(28.))
                                    .line_height(px(36.)),
                            ),
                    )
                    .child(
                        div()
                            .border_1()
                            .border_color(palette.border)
                            .rounded(px(10.))
                            .hover(|field| field.border_color(palette.border_strong))
                            .child(
                                Textarea::new(&self.instructions)
                                    .aria_label("Instructions")
                                    .appearance(false)
                                    .px(px(2.))
                                    .py(px(2.))
                                    .text_size(px(13.))
                                    .line_height(px(20.)),
                            ),
                    ),
            )
            .child(Self::look(&threads.bot, cx))
            .child(self.voice(&threads, cx))
            .into_any_element()
    }
}
