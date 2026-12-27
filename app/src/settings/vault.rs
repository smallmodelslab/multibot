//! The vault: the logins, contact info and secrets Multibot fills in and uses,
//! without seeing a password or a secret.

use std::{collections::HashSet, path::PathBuf};

use anyhow::{Result, bail};
use gpui::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use multibot_client::protocol::feature_command;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    csv::{Imported, LARGEST, logins_of},
    parts::{
        Doing, Forms, feature_hold, follow, form, info, input, labeled, nothing, on_escape,
        respell, stands, start_in, written,
    },
};
use crate::{
    store::{self, Key},
    theme::ActivePalette as _,
    ui::{
        Held as _, IconName, boxed, confirm, headed, icon, icon_button, main_button, menu_icon,
        quiet_button, red_button, row,
    },
};

/// Past this many, there is a field to find one in.
const MANY: usize = 8;
const NEW: &str = "new-item";

#[derive(Clone, Debug, Deserialize)]
struct Login {
    id: String,
    /// Its origin, such as https://github.com.
    website: String,
    username: String,
    hint: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Secret {
    id: String,
    name: String,
    description: String,
}

/// `src/shared/features/vault.ts`.
#[derive(Clone, Debug, Deserialize)]
struct Vault {
    logins: Vec<Login>,
    /// Each with its `id`, `nickname`, `hint`, and `CONTACT`'s fields.
    contacts: Vec<Map<String, Value>>,
    secrets: Vec<Secret>,
}

const CONTACT: [(&str, &str); 11] = [
    ("first_name", "First name"),
    ("last_name", "Last name"),
    ("email", "Email"),
    ("phone", "Phone"),
    ("company", "Company"),
    ("address_line_1", "Address"),
    ("address_line_2", "Apartment or suite"),
    ("city", "City"),
    ("region", "State or province"),
    ("postal_code", "Postal code"),
    ("country", "Country"),
];

fn key() -> Key {
    Key::feature("vault", "list", None, Value::Null)
}

/// A site as the user knows it, saying so when it isn't https.
fn site(origin: &str) -> &str {
    let bare = origin.strip_prefix("https://").unwrap_or(origin);
    bare.strip_prefix("www.").unwrap_or(bare)
}

fn joined<'a>(parts: impl IntoIterator<Item = &'a str>, with: &str) -> String {
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(with)
}

fn login_name(website: &str, username: &str) -> String {
    joined([site(website), username], ", ")
}

fn said<'a>(contact: &'a Map<String, Value>, field: &str) -> &'a str {
    contact
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Runs a command, and settles once the list shows what came of it.
fn keep(name: &str, input: Value, cx: &mut App) -> gpui::Task<Result<Value>> {
    let kept = store::call::<Value>(feature_command("vault", name, None, input), cx);
    cx.spawn(async move |cx| {
        let answer = kept.await?;
        cx.update(|cx| store::reload(&key(), cx)).await.ok();
        Ok(answer)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Login,
    Contact,
    Secret,
}

impl Kind {
    fn icon(self) -> IconName {
        match self {
            Self::Login => IconName::Globe,
            Self::Contact => IconName::ContactRound,
            Self::Secret => IconName::KeyRound,
        }
    }
}

/// One thing in the vault, as its row and form show it.
#[derive(Clone)]
struct Entry {
    kind: Kind,
    id: String,
    name: String,
    about: String,
    /// What it says, by field.
    says: Map<String, Value>,
}

fn entries(vault: &Vault) -> Vec<Entry> {
    let says = |fields: &[(&str, &str)]| {
        fields
            .iter()
            .map(|(field, text)| ((*field).to_owned(), Value::from(*text)))
            .collect()
    };
    let mut logins: Vec<&Login> = vault.logins.iter().collect();
    logins.sort_by_cached_key(|login| login_name(&login.website, &login.username).to_lowercase());
    let mut secrets: Vec<&Secret> = vault.secrets.iter().collect();
    secrets.sort_by(|a, b| a.name.cmp(&b.name));
    let logins = logins.into_iter().map(|login| Entry {
        kind: Kind::Login,
        id: login.id.clone(),
        name: site(&login.website).into(),
        about: joined([login.username.as_str(), &login.hint], " · "),
        says: says(&[
            ("website", &login.website),
            ("username", &login.username),
            ("hint", &login.hint),
        ]),
    });
    let contacts = vault.contacts.iter().map(|contact| {
        let full = joined(
            [said(contact, "first_name"), said(contact, "last_name")],
            " ",
        );
        let name = [said(contact, "nickname"), &full, "Contact info"]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_owned();
        let place = joined(
            [said(contact, "address_line_1"), said(contact, "city")],
            ", ",
        );
        let reached = if place.is_empty() {
            said(contact, "email")
        } else {
            &place
        };
        let called = if full == name { "" } else { &full };
        Entry {
            kind: Kind::Contact,
            id: said(contact, "id").into(),
            about: joined([called, reached, said(contact, "hint")], " · "),
            name,
            says: contact.clone(),
        }
    });
    let secrets = secrets.into_iter().map(|secret| Entry {
        kind: Kind::Secret,
        id: secret.id.clone(),
        name: secret.name.clone(),
        about: secret.description.clone(),
        says: says(&[("name", &secret.name), ("description", &secret.description)]),
    });
    logins.chain(contacts).chain(secrets).collect()
}

/// What stands for a line's end in a field of one line, so that a key file
/// keeps its lines.
const LINE: char = '\u{e000}';

struct Field {
    id: &'static str,
    label: &'static str,
    state: Entity<InputState>,
}

/// One thing in the vault under its row, or a new one.
struct ItemForm {
    kind: Kind,
    /// Its id and name, once it is in the vault.
    item: Option<(String, String)>,
    /// A login's origin, which its website stays while it is left as shown.
    website: Option<String>,
    fields: Vec<Field>,
    saving: Doing,
    removing: Doing,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for ItemForm {}

impl ItemForm {
    fn new(kind: Kind, entry: Option<&Entry>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let old = entry.is_some();
        let hint = (
            "hint",
            "Hint",
            "When Multibot should use it, such as for work purchases",
        );
        let parts: Vec<(&'static str, &'static str, &'static str)> = match kind {
            Kind::Login => vec![
                ("website", "Website", "github.com"),
                ("username", "Username or email", ""),
                (
                    "password",
                    "Password",
                    if old {
                        "Saved. Type a new one to change it"
                    } else {
                        ""
                    },
                ),
                hint,
            ],
            Kind::Contact => [("nickname", "Call it", "Home")]
                .into_iter()
                .chain(CONTACT.map(|(id, label)| (id, label, "")))
                .chain([hint])
                .collect(),
            Kind::Secret => vec![
                ("name", "Name", "GITHUB_TOKEN"),
                (
                    "description",
                    "What it is",
                    "Multibot sees this, never the secret",
                ),
                (
                    "value",
                    "Secret",
                    if old {
                        "Saved. Type a new one to replace it"
                    } else {
                        ""
                    },
                ),
            ],
        };
        let mut subscriptions = Vec::new();
        let fields: Vec<Field> = parts
            .into_iter()
            .map(|(id, label, placeholder)| {
                let before = entry.map_or("", |entry| said(&entry.says, id));
                let before = if id == "website" {
                    site(before)
                } else {
                    before
                }
                .to_owned();
                let state = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .masked(matches!(id, "password" | "value"))
                        .default_value(before)
                });
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    move |this, state, event, window, cx| match event {
                        InputEvent::Change => {
                            // It is named as an environment variable.
                            if id == "name" {
                                let spelled =
                                    |name: &str| name.to_ascii_uppercase().replace([' ', '-'], "_");
                                respell(state, spelled, window, cx);
                            }
                            this.saving.problem = None;
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        _ => {}
                    },
                ));
                Field { id, label, state }
            })
            .collect();
        start_in(&fields[0].state, window, cx);
        Self {
            kind,
            item: entry.map(|entry| (entry.id.clone(), entry.name.clone())),
            website: entry.map(|entry| said(&entry.says, "website").to_owned()),
            fields,
            saving: Doing::default(),
            removing: Doing::default(),
            _subscriptions: subscriptions,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.busy || self.removing.busy {
            return;
        }
        let mut item: Map<String, Value> = self
            .fields
            .iter()
            .map(|field| {
                let text = field.state.read(cx).value().replace(LINE, "\n");
                (field.id.to_owned(), Value::from(text))
            })
            .collect();
        if let Some((id, _)) = &self.item {
            item.insert("id".into(), id.as_str().into());
        }
        if let Some(website) = &self.website
            && said(&item, "website") == site(website)
        {
            item.insert("website".into(), website.as_str().into());
        }
        let name = match self.kind {
            Kind::Login => "saveLogin",
            Kind::Contact => "saveContact",
            Kind::Secret => "saveSecret",
        };
        let kept = keep(name, item.into(), cx);
        follow(
            self,
            |this| &mut this.saving,
            kept,
            window,
            cx,
            |_, _, _, cx| cx.emit(DismissEvent),
        );
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name)) = self.item.clone() else {
            return;
        };
        let sure = confirm(
            format!("Remove {name} from your vault?"),
            Some("Multibot can't use it after that.".into()),
            "Remove",
            true,
            window,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if sure.await == Ok(true) {
                this.update_in(cx, |this, window, cx| {
                    this.saving.problem = None;
                    let gone = keep("remove", json!({ "id": id }), cx);
                    follow(
                        this,
                        |this| &mut this.removing,
                        gone,
                        window,
                        cx,
                        |_, _, _, cx| cx.emit(DismissEvent),
                    );
                })
                .ok();
            }
        })
        .detach();
    }
}

impl Render for ItemForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.saving.busy || self.removing.busy;
        let fields: Vec<AnyElement> = self
            .fields
            .iter()
            .map(|field| {
                let state = field.state.clone();
                let control =
                    input(&field.state, field.label, busy).when(field.id == "value", |control| {
                        control.on_paste(move |item, window, cx| {
                            let Some(text) = item.text().filter(|text| text.trim().contains('\n'))
                            else {
                                return false;
                            };
                            let line = text
                                .trim()
                                .replace("\r\n", "\n")
                                .replace('\n', &LINE.to_string());
                            state.update(cx, |state, cx| state.insert(line, window, cx));
                            true
                        })
                    });
                labeled(field.label, control, cx).into_any_element()
            })
            .collect();
        let problem = self
            .saving
            .problem
            .clone()
            .or_else(|| self.removing.problem.clone());
        let buttons = h_flex()
            .w_full()
            .gap(px(6.))
            .children(self.item.as_ref().map(|_| {
                red_button("remove-item", "Remove", cx)
                    .ml(px(-8.))
                    .loading(self.removing.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))
            }))
            .child(div().flex_1())
            .child(
                quiet_button("cancel-item", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            )
            .child(
                main_button("save-item", "Save")
                    .loading(self.saving.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            );
        let close = cx.listener(|_, (), _, cx| cx.emit(DismissEvent));
        on_escape(
            form(fields, problem.as_ref(), buttons, cx),
            move |window, cx| close(&(), window, cx),
        )
    }
}

fn count_of(count: usize) -> String {
    match count {
        1 => "1 login".into(),
        _ => format!("{count} logins"),
    }
}

/// The logins of a CSV file: which are ready, which are here already and which
/// can't come, before any is taken.
struct Import {
    found: Vec<Imported>,
    reading: Doing,
    taking: Doing,
    added: Option<usize>,
}

impl EventEmitter<DismissEvent> for Import {}

impl Import {
    fn new(file: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            found: Vec::new(),
            reading: Doing::default(),
            taking: Doing::default(),
            added: None,
        };
        this.read(file, window, cx);
        this
    }

    fn read(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.found.clear();
        self.taking.clear();
        let read = cx.background_spawn(async move {
            if std::fs::metadata(&file)?.len() > LARGEST {
                bail!("Choose a CSV file under 5 MB.");
            }
            logins_of(&String::from_utf8_lossy(&std::fs::read(&file)?))
        });
        follow(
            self,
            |this| &mut this.reading,
            read,
            window,
            cx,
            |this, found, _, _| this.found = found,
        );
    }

    /// Those found, each with why it is left out if it is.
    fn sorted(&self, cx: &mut App) -> Vec<(&Imported, Option<&'static str>)> {
        let vault = store::read::<Vault>(&key(), cx);
        let mut have: HashSet<String> = vault
            .iter()
            .flat_map(|vault| &vault.logins)
            .map(|login| login_name(&login.website, &login.username))
            .collect();
        self.found
            .iter()
            .map(|login| {
                let why = login.problem.or_else(|| {
                    let new = have.insert(login_name(&login.website, &login.username));
                    (!new).then_some("Already saved")
                });
                (login, why)
            })
            .collect()
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.taking.busy {
            return;
        }
        let ready: Vec<Value> = self
            .sorted(cx)
            .into_iter()
            .filter(|(_, why)| why.is_none())
            .map(|(login, _)| {
                json!({
                    "website": login.website,
                    "username": login.username,
                    "password": login.password,
                })
            })
            .collect();
        let taken = keep("importLogins", ready.into(), cx);
        follow(
            self,
            |this| &mut this.taking,
            taken,
            window,
            cx,
            |this, added, _, _| {
                this.added = Some(added.as_u64().unwrap_or_default() as usize);
                // The passwords aren't kept here once they are in the vault.
                this.found.clear();
            },
        );
    }
}

impl Render for Import {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.palette();
        let dismiss = cx.listener(|_, (), _, cx| cx.emit(DismissEvent));
        if let Some(added) = self.added {
            let said = format!(
                "Imported {}. Delete the CSV file now: anyone who opens it can read every password in it.",
                count_of(added)
            );
            let done = main_button("done-importing", "Done")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
            return on_escape(
                form([div().child(said).into_any_element()], None, done, cx),
                move |window, cx| dismiss(&(), window, cx),
            );
        }
        let sorted = self.sorted(cx);
        let ready = sorted.iter().filter(|(_, why)| why.is_none()).count();
        let rows: Vec<_> = sorted
            .into_iter()
            .map(|(login, why)| {
                let site = match site(&login.website) {
                    "" => "No website",
                    site => site,
                };
                let muted = || div().text_color(colors.text_muted);
                h_flex()
                    .h(px(26.))
                    .gap(px(8.))
                    .when(why.is_some(), |row| row.text_color(colors.text_muted))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(SharedString::from(site.to_owned())),
                    )
                    .child(
                        muted()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(login.username.clone())),
                    )
                    .children(why.map(|why| muted().flex_shrink_0().child(why)))
            })
            .collect();
        let list = div()
            .id("imported")
            .max_h(px(260.))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element();
        let reading = self.reading.busy;
        let hold = if reading {
            Some("Reading the file…")
        } else if self.reading.problem.is_some() {
            Some("Choose another file first")
        } else if ready == 0 {
            Some("Nothing in this file is new to your vault")
        } else {
            None
        };
        let buttons = h_flex()
            .gap(px(6.))
            .child(
                quiet_button("cancel-import", "Cancel")
                    .ghost()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
            )
            .children((!reading && ready == 0).then(|| {
                quiet_button("choose-another", "Choose another file").on_click(cx.listener(
                    |_, _, window, cx| {
                        choose(window, cx, |this, file, window, cx| {
                            this.read(file, window, cx);
                        });
                    },
                ))
            }))
            .child(
                main_button(
                    "import",
                    if ready == 0 {
                        "Import".to_owned()
                    } else {
                        format!("Import {}", count_of(ready))
                    },
                )
                .loading(self.taking.busy)
                .on_click(cx.listener(|this, _, window, cx| this.take(window, cx)))
                .held(hold),
            );
        let problem = self
            .reading
            .problem
            .as_ref()
            .or(self.taking.problem.as_ref());
        on_escape(form([list], problem, buttons, cx), move |window, cx| {
            dismiss(&(), window, cx);
        })
    }
}

/// Has the user choose the CSV file.
fn choose<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    chosen: impl FnOnce(&mut V, PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
    let asked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        if let Ok(Ok(Some(files))) = asked.await
            && let Some(file) = files.into_iter().next()
        {
            this.update_in(cx, |this, window, cx| chosen(this, file, window, cx))
                .ok();
        }
    })
    .detach();
}

pub struct VaultSettings {
    find: Entity<InputState>,
    forms: Forms,
    _subscriptions: Vec<Subscription>,
}

impl VaultSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = written("", "Find", window, cx);
        Self {
            _subscriptions: vec![
                cx.observe(&store::store(cx), |_, _, cx| cx.notify()),
                cx.observe(&find, |_, _, cx| cx.notify()),
            ],
            find,
            forms: Forms::default(),
        }
    }

    fn show<F: Render + EventEmitter<DismissEvent>>(
        &mut self,
        of: impl Into<SharedString>,
        form: Entity<F>,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(&form, |this, _, _: &DismissEvent, cx| {
            this.forms.close();
            cx.notify();
        })
        .detach();
        self.forms.open(of, form);
        cx.notify();
    }

    fn open(
        &mut self,
        kind: Kind,
        entry: Option<&Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = entry.map_or_else(|| NEW.to_owned(), |entry| entry.id.clone());
        let form = cx.new(|cx| ItemForm::new(kind, entry, window, cx));
        self.show(of, form, cx);
    }

    fn import(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| Import::new(file, window, cx));
        self.show(NEW, form, cx);
    }

    /// One of them, which may be the first or the last thing in the card.
    fn entry(
        &mut self,
        entry: Entry,
        first: bool,
        last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.forms.is_open(&entry.id);
        let (_, form) = self.forms.of(&entry.id, window, cx);
        let hover = cx.palette().hover;
        let line = div()
            .id(SharedString::from(entry.id.clone()))
            .cursor_pointer()
            .when(first, |line| line.rounded_t(px(9.)))
            .when(last && form.is_none(), |line| line.rounded_b(px(9.)))
            .hover(move |line| line.bg(hover))
            .child(
                row(stands(entry.name.clone(), entry.about.clone(), None, cx))
                    .icon(icon(entry.kind.icon())),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if open {
                    this.forms.close();
                    cx.notify();
                } else {
                    this.open(entry.kind, Some(&entry), window, cx);
                }
            }));
        v_flex().child(line).children(form).into_any_element()
    }

    fn add(hold: Option<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        let button = icon_button("new-vault-item", IconName::Plus, "New item");
        if hold.is_some() {
            return button.held(hold).into_any_element();
        }
        let this = cx.entity();
        button
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let add = |name: &'static str, kind: Kind| {
                    let this = this.clone();
                    PopupMenuItem::new(name)
                        .icon(menu_icon(kind.icon()))
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.open(kind, None, window, cx));
                        })
                };
                let import = {
                    let this = this.clone();
                    PopupMenuItem::new("Import from CSV…")
                        .icon(menu_icon(IconName::FileUp))
                        .on_click(move |_, window, cx| {
                            this.update(cx, |_, cx| choose(window, cx, Self::import));
                        })
                };
                menu.min_w(px(180.))
                    .item(add("Login", Kind::Login))
                    .item(add("Contact info", Kind::Contact))
                    .item(add("Secret", Kind::Secret))
                    .separator()
                    .item(import)
            })
            .into_any_element()
    }
}

impl Render for VaultSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vault = store::read::<Vault>(&key(), cx);
        let Some(state) = store::state(cx) else {
            return div().into_any_element();
        };
        let hold = feature_hold("vault", &state).or_else(|| match vault {
            Some(_) => None,
            None => {
                Some(store::failure(&key(), cx).unwrap_or_else(|| "Reading your vault…".into()))
            }
        });
        let all = vault.as_deref().map(entries).unwrap_or_default();
        let many = all.len() > MANY;
        let wanted = if many {
            self.find.read(cx).value().trim().to_lowercase()
        } else {
            String::new()
        };
        let shown: Vec<Entry> = all
            .into_iter()
            .filter(|entry| {
                [&entry.name, &entry.about]
                    .iter()
                    .any(|words| words.to_lowercase().contains(&wanted))
            })
            .collect();
        let empty = shown.is_empty().then(|| match &hold {
            Some(why) => why.clone(),
            None if !wanted.is_empty() => "Nothing in your vault matches.".into(),
            None => "Nothing yet".into(),
        });
        let (_, form) = self.forms.of(NEW, window, cx);
        let top = form.is_none() && !many;
        let end = shown.len().saturating_sub(1);
        let rows: Vec<AnyElement> = shown
            .into_iter()
            .enumerate()
            .map(|(at, entry)| self.entry(entry, top && at == 0, at == end, window, cx))
            .collect();
        // A form for the first one is there instead of words that say so.
        let empty = empty.filter(|_| form.is_none() || hold.is_some());
        let head = h_flex()
            .child(info(
                "about-vault",
                "Every thread can fill these in and use them, and none sees a password or a secret. Each of your servers keeps them, sealed.",
                cx,
            ))
            .child(Self::add(hold, cx));
        headed("Vault", head)
            .child(
                boxed()
                    .children(form)
                    .children(many.then(|| {
                        Input::new(&self.find)
                            .appearance(false)
                            .aria_label("Find in your vault")
                            .prefix(icon(IconName::Search).text_color(cx.palette().text_muted))
                            .h(px(36.))
                            .px(px(12.))
                            .text_size(px(13.))
                    }))
                    .children(rows)
                    .children(empty.map(|empty| nothing(empty, cx))),
            )
            .into_any_element()
    }
}
