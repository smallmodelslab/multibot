use gpui::{App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, WindowOptions, div};
use gpui_component::{Root, button::Button};

struct Hello;
impl Render for Hello {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("Multibot").child(Button::new("go").label("Go"))
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            let view = cx.new(|_| Hello);
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap();
    });
}
