use osaiku_runtime::assistant::{
    commands::{Command, Page, Show, Topic, Wanted, ANSWER, MODEL_BYTES, TOPICS},
    facts::Fact,
    open::{Open, Pending, Tool, ASK, BYTES},
    subjects::{self, Subject},
};
use osaiku_runtime::process::{ProcessEndpoint, ProcessId};

#[test]
fn commands_of_the_list_are_known_and_nothing_else_is_done() {
    use Command::*;
    for (text, command) in [
        ("/show memory", Show(self::Show::Memory)),
        (" /show processor\n", Show(self::Show::Processor)),
        ("/show updates", Show(self::Show::Updates)),
        ("/program notepad", Program("notepad")),
        ("/open Mój program", Open("Mój program")),
        ("/close all", Close("all")),
        ("/settings sound", Settings(Page::Sound)),
        ("/power off", Power),
        ("/power logout", Power),
        ("/ask", Ask),
        ("/show time", Show(self::Show::Time)),
        ("/help report-usb", Help(Topic::of("report-usb").unwrap())),
        // What is not on the list goes to a model that writes.
        ("", Ask),
        ("/", Ask),
        ("/show", Ask),
        ("/show secrets", Ask),
        ("/settings kernel", Ask),
        ("/power", Ask),
        ("/power now", Ask),
        ("/open", Ask),
        ("/open  ", Ask),
        ("/open a\nb", Ask),
        ("/delete everything", Ask),
        ("/help", Ask),
        ("/help me", Ask),
        ("/help osaiku aki", Ask),
        // Words are no command, however sure they sound.
        ("Naciśnij Win+L.", Ask),
        ("OSAIKU ma 514 banków.", Ask),
        ("/showmemory", Ask),
        ("tak\0", Ask),
    ] {
        assert_eq!(Command::parse(text), command, "{text:?}");
    }
    let long = format!("/open {}", "x".repeat(65));
    assert_eq!(Command::parse(&long), Ask);
    assert_eq!(Command::parse(&long[..long.len() - 1]), Open(&long[6..70]));
}
#[test]
fn the_log_gets_a_number_of_its_own_for_every_command() {
    let mut seen = vec![Command::Words("a").number()];
    for topic in TOPICS {
        let command = Command::parse(&format!("/help {topic}")).number();
        assert_ne!(command, 0, "{topic}");
        seen.push(command);
    }
    for text in [
        "/ask",
        "/program a",
        "/open a",
        "/close a",
        "/power off",
        "/show memory",
        "/show programs",
        "/show errors",
        "/show disk",
        "/show battery",
        "/show network",
        "/show updates",
        "/show processor",
        "/show time",
        "/settings language",
        "/settings time",
        "/settings keyboard",
        "/settings programs",
        "/settings theme",
        "/settings pointer",
        "/settings sound",
        "/settings accounts",
    ] {
        seen.push(Command::parse(text).number());
    }
    let all = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), all);
}
#[test]
fn a_subject_is_the_command_that_shows_the_same() {
    for (number, fact) in [
        None,
        Some(Fact::Resources),
        Some(Fact::Programs),
        Some(Fact::Errors),
    ]
    .into_iter()
    .enumerate()
    {
        let subject = Subject::decode(number as u64).unwrap();
        let shown = match Command::parse(subject.command()) {
            Command::Show(what) => what.fact(),
            Command::Ask => None,
            other => panic!("{other:?}"),
        };
        assert_eq!(shown, fact);
    }
    // The window tells the two files apart by their length.
    assert_ne!(MODEL_BYTES, subjects::MODEL_BYTES);
    for wanted in [Wanted::Command, Wanted::Words] {
        assert_eq!(Wanted::decode(wanted as u64), Some(wanted));
    }
    assert_eq!((Wanted::decode(0), Wanted::decode(3)), (None, None));
    assert!(ANSWER < 1 << 16);
}
#[test]
fn a_window_to_show_is_named_whole_or_not_at_all() {
    let owner = ProcessEndpoint::new(ProcessId(30), 4);
    let window = Open::Window {
        window: 7,
        incarnation: 2,
        owner,
    };
    for open in [
        Open::Tool(Tool::Files),
        Open::Tool(Tool::Packages),
        Open::Tool(Tool::Devices),
        Open::Tool(Tool::Network),
        Open::Tool(Tool::Updates),
        window,
    ] {
        let bytes = open.encode();
        assert_eq!(Open::decode(&bytes), Some(open));
        // Nothing hangs behind it and nothing is missing.
        assert_eq!(Open::decode(&bytes[..BYTES - 1]), None);
        assert_eq!(Open::decode(&[&bytes[..], &[0]].concat()), None);
        for word in 0..5 {
            let mut bytes = bytes;
            bytes[word * 8 + 7] ^= 0x80;
            let known = Open::decode(&bytes);
            assert_ne!(known, Some(open));
            if word < 2 || matches!(open, Open::Tool(_)) {
                assert_eq!(known, None);
            }
        }
    }
    for (window, incarnation, owner) in [
        (0, 2, owner),
        (7, 0, owner),
        (7, 2, ProcessEndpoint::unbound(ProcessId(30))),
    ] {
        let bytes = Open::Window {
            window,
            incarnation,
            owner,
        }
        .encode();
        assert_eq!(Open::decode(&bytes), None);
    }
    assert_eq!((Open::decode(b""), Open::decode(&ASK)), (None, None));
}
#[test]
fn the_desktop_gets_a_wanted_window_once_and_soon() {
    let open = Open::Tool(Tool::Files);
    let mut wanted = Pending::NONE;
    assert_eq!(wanted.answer(&ASK, Some(0)), Some(ASK));
    wanted.want(open, 1_000);
    // Another message is not the desktop's question and takes nothing.
    for other in [&ASK[..BYTES - 1], &open.encode()[..], b""] {
        assert_eq!(wanted.answer(other, Some(1_000)), None);
    }
    assert_eq!(wanted.answer(&ASK, Some(1_020)), Some(open.encode()));
    assert_eq!(wanted.answer(&ASK, Some(1_021)), Some(ASK));
    // Too late, before it was wanted, or without a clock: nothing, ever.
    for now in [Some(1_000 + Pending::MS), Some(999), None] {
        wanted.want(open, 1_000);
        assert_eq!(wanted.answer(&ASK, now), Some(ASK));
        assert_eq!(wanted.answer(&ASK, Some(1_000)), Some(ASK));
    }
    wanted.want(open, 1_000);
    wanted.want(Open::Tool(Tool::Network), 1_001);
    let last = wanted.answer(&ASK, Some(1_002)).unwrap();
    assert_eq!(Open::decode(&last), Some(Open::Tool(Tool::Network)));
}
