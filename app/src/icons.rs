//! What a thread is drawn with where the bot's threads are listed: an icon of
//! its own, which the runtime picks once the thread has a name and the user can
//! change.

use gpui::{
    App, ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    Selectable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use multibot_client::protocol::{Thread, Threads, feature_command};
use serde_json::json;

use crate::{
    cards::{self, hosts},
    store::{self, Key},
    talk::{self, Talk},
    ui::{Held as _, IconName, heading, icon, muted},
};

/// Every icon a thread comes with, as `src/shared/icons.ts` has them.
const ICONS: [IconName; 100] = [
    IconName::Briefcase,
    IconName::Building2,
    IconName::Landmark,
    IconName::House,
    IconName::ShoppingCart,
    IconName::ShoppingBag,
    IconName::CreditCard,
    IconName::Banknote,
    IconName::ChartLine,
    IconName::ChartPie,
    IconName::Calendar,
    IconName::Clock,
    IconName::Bell,
    IconName::Mail,
    IconName::Inbox,
    IconName::Send,
    IconName::Phone,
    IconName::Megaphone,
    IconName::Newspaper,
    IconName::Languages,
    IconName::BookOpen,
    IconName::Library,
    IconName::GraduationCap,
    IconName::NotebookPen,
    IconName::FileText,
    IconName::Signature,
    IconName::Folder,
    IconName::Archive,
    IconName::ListChecks,
    IconName::Search,
    IconName::Globe,
    IconName::Map,
    IconName::Compass,
    IconName::Plane,
    IconName::Car,
    IconName::TrainFront,
    IconName::Bike,
    IconName::Ship,
    IconName::Luggage,
    IconName::Bed,
    IconName::Utensils,
    IconName::Coffee,
    IconName::Wine,
    IconName::Cake,
    IconName::Gift,
    IconName::Heart,
    IconName::Stethoscope,
    IconName::Pill,
    IconName::Dumbbell,
    IconName::Trophy,
    IconName::Users,
    IconName::Crown,
    IconName::Shield,
    IconName::Key,
    IconName::CodeXml,
    IconName::Terminal,
    IconName::Bug,
    IconName::GitBranch,
    IconName::Database,
    IconName::Server,
    IconName::Cpu,
    IconName::Smartphone,
    IconName::Laptop,
    IconName::Cloud,
    IconName::Wifi,
    IconName::Brain,
    IconName::Puzzle,
    IconName::Wrench,
    IconName::Hammer,
    IconName::Palette,
    IconName::Camera,
    IconName::Image,
    IconName::Film,
    IconName::Music,
    IconName::Mic,
    IconName::Headphones,
    IconName::Gamepad2,
    IconName::Dices,
    IconName::Ticket,
    IconName::Star,
    IconName::Flag,
    IconName::Target,
    IconName::Zap,
    IconName::Flame,
    IconName::Lightbulb,
    IconName::Sun,
    IconName::Moon,
    IconName::Snowflake,
    IconName::Umbrella,
    IconName::Leaf,
    IconName::TreePine,
    IconName::Mountain,
    IconName::PawPrint,
    IconName::Bird,
    IconName::Fish,
    IconName::Atom,
    IconName::TestTube,
    IconName::Package,
    IconName::Truck,
    IconName::Shirt,
];

/// An icon's name in Lucide, which the servers know it by.
fn name(icon: IconName) -> SharedString {
    let path = icon.path();
    let name = path
        .strip_prefix("icons/")
        .and_then(|path| path.strip_suffix(".svg"));
    name.unwrap_or(&path).to_owned().into()
}

/// A thread's icon, or every thread's mark until it has one.
pub fn of(thread: &Thread) -> IconName {
    thread
        .icon
        .as_deref()
        .and_then(|icon| ICONS.into_iter().find(|each| name(*each) == icon))
        .unwrap_or(IconName::MessageSquare)
}

fn pick(talk: &Talk, icon: &SharedString, cx: &mut App) {
    store::patch::<Threads>(&Key::Threads, cx, |threads| {
        for thread in &mut threads.threads {
            if *thread.id == *talk.id {
                thread.icon = Some(icon.to_string());
            }
        }
    });
    let set = feature_command("icons", "set", Some(&talk.id), json!({ "icon": &**icon }));
    store::send(set, Some(Key::Threads), cx);
}

/// Has the user pick another icon for a thread.
pub fn open(talk: &Talk, window: &mut Window, cx: &mut App) {
    let id = talk.id.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let Some(talk) = talk::talk(&id, cx) else {
            return dialog;
        };
        let chosen = of(&talk.thread);
        let hold = cards::hold("icons", &talk, &hosts(cx));
        dialog
            .w(px(400.))
            .title(heading("Change thread icon"))
            .when_some(hold.clone(), |dialog, why| dialog.child(muted(why, cx)))
            .child(div().grid().grid_cols(10).children(ICONS.map(|each| {
                let (name, talk) = (name(each), talk.clone());
                Button::new(SharedString::from(format!("icon-{name}")))
                    .ghost()
                    .w_full()
                    .h(px(36.))
                    .px_0()
                    .rounded(px(8.))
                    .icon(icon(each))
                    .accessibility_label(name.replace('-', " "))
                    .selected(each == chosen)
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        pick(&talk, &name, cx);
                    })
                    .held(hold.clone())
            })))
    });
}
