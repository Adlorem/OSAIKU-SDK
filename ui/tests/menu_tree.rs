#![cfg(feature = "compiler")]
//! Menus of any depth in a window: where their levels go, what the pointer and
//! the keyboard do in them, and what is left out where there is no room.
use osaiku_ui::{
    compiler::compile,
    input::{self, Event, Key},
    layout::{Layout, Rect},
    menu::{self, Entry, Menu, Outcome, State, Tree},
    paint::Scene,
    raster,
    surface::Element,
    text_area::edit,
    text_model::{self, Model, Text},
    theme::Theme,
    tooltip, *,
};

const HTML: &str = r#"<main id="root"><nav class="menu-bar" id="menu-bar"><ui-menu-title class="menu-title" id="menu-file" action="menu-file" bind:selected="file-menu-open">Plik</ui-menu-title><ui-menu-title class="menu-title" id="menu-edit" action="menu-edit" bind:selected="edit-menu-open">Edycja</ui-menu-title><ui-menu-title class="menu-title" id="menu-long" action="menu-long" bind:selected="long-menu-open">Długie</ui-menu-title></nav><ui-text-area id="editor" action="editor"></ui-text-area><button id="button" action="button">Przycisk</button><ui-popup-menu class="menu" id="menu" action="menu-close" hidden><ui-menu-item class="menu-item" id="menu-item"></ui-menu-item><ui-separator class="menu-line" id="menu-line"></ui-separator></ui-popup-menu></main>"#;
const CSS: &str = "main { padding:0px; } #editor { flex-grow:1; }";
const BAR: [Menu; 3] = [
    Menu::named("file"),
    Menu::named("edit"),
    Menu::named("long"),
];
const ID: Identity = Identity {
    epoch: 1,
    owner: 8,
    window: 4,
    incarnation: 2,
    revision: 7,
};
const WIDTH: u32 = 1000;
const HEIGHT: u32 = 620;

struct App(State);
impl Tree for App {
    fn bar(&self) -> &[Menu] {
        &BAR
    }
    fn entries(&self, menu: u32, each: &mut dyn FnMut(Entry<'_>)) {
        let deeper = |n: u32| symbol("deep").wrapping_add(n);
        if menu == symbol("file-menu") {
            each(Entry::more("Nowy", symbol("new")).icon("new"));
            each(Entry::more("Otwórz", symbol("recent")).icon("open"));
            each(Entry::LINE);
            each(
                Entry::new("Zapisz", symbol("save"))
                    .keys("Ctrl+S")
                    .icon("save"),
            );
            each(
                Entry::new("Zapisz jako...", symbol("save-as"))
                    .keys("Ctrl+Shift+S")
                    .icon("save-as"),
            );
            each(Entry::LINE);
            each(Entry::more("Bardzo głęboko", deeper(0)));
            each(
                Entry::new("Wyłączone", symbol("find"))
                    .when(false)
                    .keys("Ctrl+F")
                    .icon("find"),
            );
            each(
                Entry::new("Zakończ", symbol("quit"))
                    .keys("Alt+F4")
                    .icon("close"),
            );
        } else if menu == symbol("edit-menu") {
            each(
                Entry::new("Cofnij", symbol("undo"))
                    .keys("Ctrl+Z")
                    .icon("undo"),
            );
            each(
                Entry::new("Ponów", symbol("redo"))
                    .keys("Ctrl+Y")
                    .icon("redo"),
            );
            each(Entry::new("Zawijaj wiersze", symbol("wrap")).on(true));
            each(Entry::new("Usuń", symbol("delete-selection")).keys("Del"));
            each(Entry::new("Zaznacz wszystko", symbol("select-all")).keys("Ctrl+A"));
        } else if menu == symbol("new") {
            each(Entry::new("Dokument", symbol("new-document")).keys("Ctrl+N"));
            each(Entry::new("Obraz", symbol("new-image")).icon("image"));
        } else if menu == symbol("recent") {
            each(Entry::new("brak", 0));
        } else if menu == symbol("long-menu") {
            for i in 0..60 {
                each(Entry::new(&format!("Pozycja {i}"), 1000 + i));
            }
        } else {
            let n = menu.wrapping_sub(symbol("deep"));
            if n < 30 {
                each(Entry::new("Tutaj", 500 + n));
                each(Entry::more(&format!("Poziom {}", n + 2), deeper(n + 1)));
            }
        }
    }
}
impl Model for App {
    fn text(&self, _: u32, _: &mut Text) -> core::fmt::Result {
        Err(core::fmt::Error)
    }
    fn flag(&self, key: u32) -> Option<bool> {
        self.0.flag(&BAR, key)
    }
}
struct Window {
    app: App,
    view: Box<Document>,
    size: (u32, u32),
}
impl Window {
    fn new(size: (u32, u32)) -> Self {
        let mut w = Self {
            app: App(State::CLOSED),
            view: Box::new(Document::EMPTY),
            size,
        };
        w.draw();
        w
    }
    fn draw(&mut self) {
        let template = compile(HTML, CSS).unwrap();
        text_model::bind_into(&template, &self.app, &mut self.view).unwrap();
        let mut layout = Layout::EMPTY;
        let (width, height) = self.size;
        Layout::compute_into(&self.view, width, height, &[0; MAX_NODES], &mut layout).unwrap();
        self.view.set_focus(symbol("button"));
        let state = self.app.0;
        state.show(&self.app, &mut self.view, &layout).unwrap();
        self.view.validate().unwrap();
        let mut wire = vec![0; MAX_WIRE];
        let len = self.view.encode(&mut wire).unwrap();
        assert_eq!(*self.view, Document::decode(&wire[..len]).unwrap());
    }
    fn scene(&self) -> Scene<'_> {
        Scene::from_document(&self.view, self.size.0, self.size.1).unwrap()
    }
    fn send(&mut self, event: Event) -> Outcome {
        event.validate(ID, &self.view).unwrap();
        self.feed(event)
    }
    fn feed(&mut self, event: Event) -> Outcome {
        let mut state = self.app.0;
        let outcome = state.event(&self.app, &event);
        self.app.0 = state;
        self.draw();
        outcome
    }
    fn key(&mut self, key: Key) -> Option<Outcome> {
        let event = input::key_event(&self.view, &self.scene(), ID, key)?;
        Some(self.send(event))
    }
    fn arrow(&mut self, key: i32) -> Outcome {
        self.key(Key::Edit(key)).unwrap()
    }
    /// The element that a press at a place goes to.
    fn hit(&self, (x, y): (i32, i32)) -> Option<usize> {
        let scene = self.scene();
        let hit = scene.layout().hit(&self.view, x, y);
        let elements: Vec<Element> = (0..usize::from(self.view.len))
            .map(|i| {
                let p = &scene.layout().nodes[i];
                let r = p.bounds.intersect(p.clip);
                let mut e = Element::default();
                e.id = self.view.nodes[i].id;
                e.state = u32::from(self.view.nodes[i].state)
                    | if p.hidden {
                        u32::from(state::HIDDEN)
                    } else {
                        0
                    }
                    | if p.disabled {
                        u32::from(state::DISABLED)
                    } else {
                        0
                    };
                e.bounds = osaiku_ui::surface::Rect {
                    x: r.x.max(0) as u32,
                    y: r.y.max(0) as u32,
                    width: r.width,
                    height: r.height,
                };
                e
            })
            .collect();
        // The copy of this policy for a sealed view agrees for whatever the
        // pointer's way is reported for.
        let sealed = tooltip::hit_elements(&self.view, &elements, x, y);
        let told = hit.filter(|i| {
            self.view.nodes[*i].kind == Kind::MenuItem
                || (tooltip::follows(&self.view) && self.view.nodes[*i].role == Role::MenuTitle)
        });
        assert_eq!(sealed, told.map_or(0, |i| self.view.nodes[i].id), "{x},{y}");
        hit
    }
    fn press_at(&mut self, at: (i32, i32)) -> Outcome {
        let node = self.view.nodes[self.hit(at).unwrap()];
        self.send(Event {
            target: ID,
            element: node.id,
            kind: input::ACTIVATE,
            value: 0,
            action: node.action,
        })
    }
    fn press(&mut self, name: &str) -> Outcome {
        let at = self.middle(name);
        self.press_at(at)
    }
    fn point(&mut self, name: &str, value: i32) -> Outcome {
        let element = self.view.nodes[self.index(name)].id;
        let event = Event {
            target: ID,
            element,
            kind: input::POINT,
            value,
            action: 0,
        };
        if value == 2 {
            // Only the runtime says this; the system refuses to pass it on.
            assert!(event.validate(ID, &self.view).is_err());
            return self.feed(event);
        }
        self.send(event)
    }
    fn index(&self, name: &str) -> usize {
        (0..usize::from(self.view.len))
            .rev()
            .find(|i| {
                let n = &self.view.nodes[*i];
                let label = self.view.text_of(*i).split('\t').next().unwrap();
                n.id == symbol(name) || (label == name && !name.is_empty())
            })
            .unwrap_or_else(|| panic!("{name} is not shown"))
    }
    fn shows(&self, name: &str) -> bool {
        self.labels().iter().any(|l| l == name)
    }
    fn labels(&self) -> Vec<String> {
        (0..usize::from(self.view.len))
            .filter(|i| self.view.nodes[*i].kind == Kind::MenuItem)
            .map(|i| self.view.text_of(i).split('\t').next().unwrap().to_string())
            .collect()
    }
    fn bounds(&self, i: usize) -> Rect {
        self.scene().layout().nodes[i].bounds
    }
    fn middle(&self, name: &str) -> (i32, i32) {
        let r = self.bounds(self.index(name));
        (r.x + r.width as i32 / 2, r.y + r.height as i32 / 2)
    }
    fn popups(&self) -> Vec<Rect> {
        let scene = self.scene();
        (0..usize::from(self.view.len))
            .filter(|i| scene.layout().is_open(&self.view, *i))
            .map(|i| scene.layout().nodes[i].bounds)
            .collect()
    }
    fn focused(&self) -> Option<&str> {
        let i = (0..usize::from(self.view.len))
            .find(|i| self.view.nodes[*i].state & state::FOCUSED != 0)?;
        self.view.text_of(i).split('\t').next()
    }
    fn picture(&self, name: &str) {
        let Ok(place) = std::env::var("MENU_PICTURES") else {
            return;
        };
        let (width, height) = self.size;
        for (theme, end) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            let scene = self
                .scene()
                .with_theme(theme)
                .with_images(&menu::icons::ICONS);
            let mut bytes = vec![0; (width * height * 4) as usize];
            let stride = (width * 4) as usize;
            for (i, rows) in bytes.chunks_mut(stride * 4).enumerate() {
                raster::rows(&scene, i as u32 * 4, rows).unwrap();
            }
            let mut out = format!("P6 {width} {height} 255\n").into_bytes();
            for p in bytes.chunks_exact(4) {
                out.extend([p[2], p[1], p[0]]);
            }
            std::fs::write(format!("{place}/{name}-{end}.ppm"), out).unwrap();
        }
    }
}

#[test]
fn one_press_switches_between_the_menus_of_the_bar() {
    let mut w = Window::new((WIDTH, HEIGHT));
    let title = w.bounds(w.index("menu-file"));
    assert_eq!(w.press("menu-file"), Outcome::Taken(true));
    assert!(w.shows("Zapisz") && !w.shows("Cofnij"));
    assert_eq!(
        (w.popups()[0].x, w.popups()[0].y),
        (title.x, title.bottom() + 2)
    );
    w.picture("file");
    assert_eq!(w.press("menu-edit"), Outcome::Taken(true));
    assert!(w.shows("Cofnij") && !w.shows("Zapisz"));
    w.picture("edit");
    assert_eq!(w.press("menu-edit"), Outcome::Taken(true));
    assert!(!w.app.0.is_open());
    // Elsewhere a press only closes, and is not the element's under it.
    w.press("menu-file");
    let at = w.middle("button");
    assert_eq!(w.press_at(at), Outcome::Taken(true));
    assert!(!w.app.0.is_open());
    // The pointer moves the choice of an open bar without a press; the press
    // that follows means the menu it sees.
    w.press("menu-file");
    assert_eq!(w.point("menu-edit", 1), Outcome::Taken(true));
    assert!(w.shows("Cofnij"));
    assert_eq!(w.press("menu-edit"), Outcome::Taken(false));
    assert!(w.shows("Cofnij"));
    w.press("menu-edit");
    assert!(!w.app.0.is_open());
}

#[test]
fn a_menu_opens_beside_its_entry_by_a_press_a_rest_or_a_key() {
    let mut w = Window::new((WIDTH, HEIGHT));
    w.press("menu-file");
    assert_eq!(w.press("Nowy"), Outcome::Taken(true));
    let (entry, popups) = (w.bounds(w.index("Nowy")), w.popups());
    assert_eq!(popups.len(), 2);
    assert_eq!((popups[1].x, popups[1].y), (popups[0].right() - 3, entry.y));
    assert_ne!(w.view.nodes[w.index("Nowy")].state & state::SELECTED, 0);
    w.picture("submenu");
    // Again does not close what the person has just asked for.
    w.press("Nowy");
    assert_eq!(w.popups().len(), 2);
    // Passing over the others changes nothing yet; staying does.
    w.point("Otwórz", 1);
    assert!(w.shows("Dokument"));
    assert_eq!(w.focused(), Some("Otwórz"));
    w.point("Otwórz", 2);
    assert!(w.shows("brak") && !w.shows("Dokument"));
    w.point("Zapisz", 1);
    assert!(w.shows("brak"));
    w.point("Zapisz", 2);
    assert_eq!(w.popups().len(), 1);
    // The arrows.
    w.arrow(edit::HOME);
    assert_eq!(w.focused(), Some("Nowy"));
    w.arrow(edit::RIGHT);
    assert_eq!(w.focused(), Some("Dokument"));
    w.arrow(edit::DOWN);
    assert_eq!(w.focused(), Some("Obraz"));
    w.arrow(edit::DOWN);
    assert_eq!(w.focused(), Some("Dokument"));
    w.arrow(edit::LEFT);
    assert_eq!((w.focused(), w.popups().len()), (Some("Nowy"), 1));
    w.arrow(edit::UP);
    assert_eq!(w.focused(), Some("Zakończ"));
    w.arrow(edit::UP);
    assert_eq!(
        w.focused(),
        Some("Bardzo głęboko"),
        "one that is off is passed over"
    );
    w.arrow(edit::HOME);
    w.arrow(edit::LEFT);
    assert_eq!(w.focused(), Some("Pozycja 0"));
    w.arrow(edit::RIGHT);
    w.arrow(edit::DOWN);
    w.arrow(edit::DOWN);
    let chosen = w.key(Key::Activate).unwrap();
    let Outcome::Command(choice) = chosen else {
        panic!("{chosen:?}")
    };
    assert_eq!(
        (choice.menu, choice.index, choice.action),
        (symbol("file-menu"), 3, symbol("save"))
    );
    assert!(!w.app.0.is_open());
    assert_eq!(
        w.focused(),
        Some("Przycisk"),
        "the application's own focus is back"
    );
}

#[test]
fn a_tree_of_many_levels_stays_in_the_window_and_closes_level_by_level() {
    for size in [(WIDTH, HEIGHT), (2560, 1440), (420, 300)] {
        let mut w = Window::new(size);
        w.press("menu-file");
        w.arrow(edit::HOME);
        while w.focused() != Some("Bardzo głęboko") {
            w.arrow(edit::DOWN);
        }
        w.arrow(edit::RIGHT);
        for level in 2..20 {
            assert_eq!(w.focused(), Some("Tutaj"));
            assert_eq!(w.popups().len(), level);
            w.arrow(edit::DOWN);
            w.arrow(edit::RIGHT);
            for p in w.popups() {
                assert!(p.x >= 0 && p.y >= 0, "{p:?}");
                assert!(
                    p.right() <= size.0 as i32 && p.bottom() <= size.1 as i32,
                    "{p:?}"
                );
            }
        }
        w.picture(&format!("deep-{}", size.0));
        // Escape closes the last level, a press outside all of them.
        let levels = w.popups().len();
        w.key(Key::Cancel).unwrap();
        assert_eq!(w.popups().len(), levels - 1);
        w.press_at((size.0 as i32 - 2, 2));
        assert!(!w.app.0.is_open());
    }
}

#[test]
fn a_press_in_an_earlier_level_or_on_a_title_leaves_the_later_ones() {
    let mut w = Window::new((WIDTH, HEIGHT));
    w.press("menu-file");
    w.press("Bardzo głęboko");
    w.press("Poziom 2");
    assert_eq!(w.popups().len(), 3);
    w.press("Nowy");
    assert_eq!(w.popups().len(), 2);
    assert!(w.shows("Dokument"));
    // Enter works for an entry of an earlier level that the pointer is on.
    w.point("Bardzo głęboko", 1);
    assert_eq!(w.key(Key::Activate), Some(Outcome::Taken(true)));
    assert!(w.shows("Poziom 2") && !w.shows("Dokument"));
    w.press("menu-edit");
    assert!(w.shows("Cofnij") && w.popups().len() == 1);
    // A switch keeps the menu open.
    let Outcome::Command(choice) = w.press("Zawijaj wiersze") else {
        panic!()
    };
    assert_eq!(choice.action, symbol("wrap"));
    assert!(w.shows("Cofnij"));
    // An entry that is off takes no press, and does not let it through.
    w.press("menu-file");
    let at = w.middle("Wyłączone");
    assert_eq!(w.hit(at), None);
    assert!(w.app.0.is_open());
}

#[test]
fn a_menu_without_room_gets_closer_rows_and_then_marks_to_move_it() {
    // Room for every entry of the first menu when they are closer together.
    let mut w = Window::new((WIDTH, 260));
    w.press("menu-file");
    assert!(w.shows("Nowy") && w.shows("Zakończ"));
    let row = w.bounds(w.index("Zapisz")).height;
    assert!((24..32).contains(&row), "{row}");
    w.arrow(edit::DOWN);
    assert_eq!(w.bounds(w.index("Nowy")).height, row);
    w.press("Nowy");
    assert_eq!(w.bounds(w.index("Nowy")).height, row);
    w.picture("low");

    let mut w = Window::new((WIDTH, HEIGHT));
    w.press("menu-long");
    let first = w.labels();
    assert!(first.contains(&"Pozycja 0".into()) && !first.contains(&"Pozycja 59".into()));
    w.picture("long");
    let wheel = |w: &mut Window, down| {
        let at = w.middle(if down { "Pozycja 10" } else { "Pozycja 12" });
        let scene = Scene::from_document(&w.view, w.size.0, w.size.1).unwrap();
        let action = if down {
            input::WHEEL_DOWN
        } else {
            input::WHEEL_UP
        };
        let i = (0..usize::from(w.view.len))
            .find(|i| w.view.nodes[*i].action == action)
            .unwrap();
        let r = scene.layout().nodes[i].bounds;
        assert!(at.0 > r.x);
        w.press_at((r.x + 20, r.y + 10))
    };
    assert_eq!(wheel(&mut w, true), Outcome::Taken(true));
    assert!(!w.shows("Pozycja 0") && w.shows("Pozycja 3"));
    assert_eq!(wheel(&mut w, false), Outcome::Taken(true));
    assert_eq!(w.labels(), first);
    // The keyboard brings what it chooses into view.
    w.arrow(edit::END);
    assert!(w.shows("Pozycja 59"));
    assert_eq!(w.focused(), Some("Pozycja 59"));
    w.picture("long-end");
}

#[test]
fn closed_menu_commands_reach_the_65th_and_128th_distinct_menus() {
    struct Wide;
    impl Tree for Wide {
        fn bar(&self) -> &[Menu] {
            &BAR[..1]
        }
        fn entries(&self, menu: u32, each: &mut dyn FnMut(Entry<'_>)) {
            if menu == BAR[0].menu {
                each(Entry::more("Disabled", 999).when(false));
                for id in 2..=128 {
                    each(Entry::more("Branch", id));
                }
            } else if menu == 65 {
                each(Entry::new("Save", symbol("save")));
            } else if menu == 128 {
                each(Entry::new("Save as", symbol("save-as")));
            } else if menu == 999 {
                each(Entry::new("Find", symbol("find")));
            }
        }
    }

    let template = compile(HTML, CSS).unwrap();
    let mut view = Box::new(Document::EMPTY);
    text_model::bind_into(&template, &App(State::CLOSED), &mut view).unwrap();
    let mut layout = Layout::EMPTY;
    Layout::compute_into(&view, WIDTH, HEIGHT, &[0; MAX_NODES], &mut layout).unwrap();
    State::CLOSED.show(&Wide, &mut view, &layout).unwrap();
    let scene = Scene::from_document(&view, WIDTH, HEIGHT).unwrap();
    let key = |name| input::key_event(&view, &scene, ID, Key::Shortcut(symbol(name)));
    for name in ["save", "save-as"] {
        let event = key(name).unwrap_or_else(|| panic!("missing shortcut for {name}"));
        event.validate(ID, &view).unwrap();
        assert_eq!((event.kind, event.action), (input::COMMAND, symbol(name)));
    }
    assert!(key("find").is_none());
}

#[test]
fn accelerators_reach_every_level_only_while_the_menus_are_closed() {
    let mut w = Window::new((WIDTH, HEIGHT));
    let mut key = |name: &str| w.key(Key::Shortcut(symbol(name)));
    for name in ["save", "save-as", "undo"] {
        let Some(Outcome::Command(choice)) = key(name) else {
            panic!("{name}")
        };
        assert_eq!((choice.menu, choice.action), (0, symbol(name)));
    }
    // One that is off, and one that no menu has.
    assert!(key("find").is_none());
    assert!(key("print").is_none());
    let keys = [
        (edit::DELETE, "delete-selection"),
        (edit::SELECT_ALL, "select-all"),
    ];
    for (value, name) in keys {
        let Some(Outcome::Command(choice)) = w.key(Key::Edit(value)) else {
            panic!("{name}")
        };
        assert_eq!((choice.menu, choice.action), (0, symbol(name)));
    }
    w.press("menu-edit");
    assert!(w.key(Key::Shortcut(symbol("save"))).is_none());
    assert!(matches!(
        w.key(Key::Shortcut(symbol("undo"))),
        Some(Outcome::Command(_))
    ));
}

#[test]
fn the_pointer_is_followed_only_over_an_open_menu() {
    let mut w = Window::new((WIDTH, HEIGHT));
    assert!(!tooltip::follows(&w.view));
    let mut hover = tooltip::Hover::EMPTY;
    let title = w.middle("menu-file");
    let mut at =
        |w: &Window, at: Option<(i32, i32)>| hover.event(&w.view, w.scene().layout(), ID, at);
    assert_eq!(at(&w, Some(title)), None);
    w.press("menu-file");
    assert!(tooltip::follows(&w.view));
    let entry = w.middle("Nowy");
    let come = at(&w, Some(entry)).unwrap();
    assert_eq!((come.kind, come.value), (input::POINT, 1));
    assert_eq!(at(&w, Some((entry.0 + 3, entry.1))), None);
    let other = at(&w, Some(w.middle("menu-edit"))).unwrap();
    assert_eq!((other.element, other.value), (symbol("menu-edit"), 1));
    let gone = at(&w, None).unwrap();
    assert_eq!((gone.kind, gone.value), (input::POINT, 0));
}
