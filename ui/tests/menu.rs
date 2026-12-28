//! What the menus answer to events: the state of an application's menus, apart
//! from how they look.
use osaiku_ui::{
    input,
    menu::{Choice, Entry, Menu, Outcome, Rest, State, Tree, CLOSE, REST_MS},
    symbol, Identity,
};

const BAR: [Menu; 2] = [Menu::named("file"), Menu::named("edit")];
const IDENTITY: Identity = Identity {
    epoch: 1,
    owner: 8,
    window: 4,
    incarnation: 2,
    revision: 7,
};
struct Menus;
impl Tree for Menus {
    fn bar(&self) -> &[Menu] {
        &BAR
    }
    fn entries(&self, menu: u32, each: &mut dyn FnMut(Entry<'_>)) {
        if menu == BAR[0].menu {
            each(Entry::new("Save", symbol("save")).keys("Ctrl+S"));
        } else if menu == BAR[1].menu {
            each(Entry::new("Undo", symbol("undo")));
        }
    }
}
fn press(state: &mut State, action: &str) -> Outcome {
    let event = input::Event {
        target: IDENTITY,
        element: symbol(action),
        kind: input::ACTIVATE,
        value: 0,
        action: symbol(action),
    };
    state.event(&Menus, &event)
}

#[test]
fn one_press_on_a_title_opens_its_menu_whichever_is_open() {
    let mut state = State::CLOSED;
    assert_eq!(press(&mut state, "menu-file"), Outcome::Taken(true));
    assert_eq!(state.root(), Some(symbol("file-menu")));
    assert_eq!(state.flag(&BAR, symbol("file-menu-open")), Some(true));
    assert_eq!(state.flag(&BAR, symbol("edit-menu-open")), Some(false));
    assert_eq!(state.flag(&BAR, symbol("something-else")), None);
    assert_eq!(press(&mut state, "menu-edit"), Outcome::Taken(true));
    assert_eq!(state.root(), Some(symbol("edit-menu")));
    assert_eq!(press(&mut state, "menu-edit"), Outcome::Taken(true));
    assert!(!state.is_open());
}

#[test]
fn the_dismissal_closes_and_other_input_is_the_applications() {
    let mut state = State::CLOSED;
    press(&mut state, "menu-file");
    assert_eq!(press(&mut state, "menu-close"), Outcome::Taken(true));
    assert!(!state.is_open());
    // A second one, sent before the person saw the first, does nothing.
    assert_eq!(symbol("menu-close"), CLOSE);
    assert_eq!(press(&mut state, "menu-close"), Outcome::Taken(false));
    assert_eq!(press(&mut state, "editor"), Outcome::Ignored);
}

#[test]
fn an_accelerator_is_a_command_like_a_press() {
    let mut state = State::CLOSED;
    let command = input::Event {
        target: IDENTITY,
        element: 5,
        kind: input::COMMAND,
        value: 0,
        action: symbol("save"),
    };
    let choice = Choice {
        menu: 0,
        index: 0,
        action: symbol("save"),
    };
    assert_eq!(state.event(&Menus, &command), Outcome::Command(choice));
}

#[test]
fn resting_is_reported_once_and_ends_with_anything_else() {
    let point = |value| input::Event {
        target: IDENTITY,
        element: 5,
        kind: input::POINT,
        value,
        action: 0,
    };
    let mut rest = Rest::EMPTY;
    rest.event(&point(1), 1000);
    assert_eq!(rest.due(1000 + REST_MS - 1), None);
    assert_eq!(rest.interval_us(1000), Some(REST_MS * 1000));
    assert_eq!(rest.due(1000 + REST_MS), Some(point(2)));
    assert_eq!(rest.due(1000 + 2 * REST_MS), None);
    rest.event(&point(1), 1000);
    rest.event(&point(0), 1001);
    assert_eq!(rest.interval_us(1001), None);
}
