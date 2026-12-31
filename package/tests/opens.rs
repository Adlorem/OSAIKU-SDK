//! The endings of the files that an application opens.
use osaiku_package::{
    opens::{Ending, Opens, MAX_BYTES, SYSTEM},
    Error,
};

#[test]
fn an_ending_is_what_stands_behind_the_last_dot() {
    for (name, ending) in [
        ("film.mp4", "mp4"),
        ("FILM.MP4", "mp4"),
        ("a.tar.gz", "gz"),
        ("zdjęcie z lata.JPeG", "jpeg"),
        (".config.toml", "toml"),
    ] {
        assert_eq!(
            Ending::of(name.as_bytes()).unwrap().as_str(),
            ending,
            "{name}"
        );
    }
    for name in [
        "README",
        ".profile",
        "film.",
        "film.mp 4",
        "film.żół",
        "a.abcdefghijklm",
        // In the lists this word means addresses of the web.
        "a.https",
        "",
    ] {
        assert_eq!(Ending::of(name.as_bytes()), None, "{name}");
    }
}

#[test]
fn an_ending_has_one_form_in_bytes() {
    let ending = Ending::new(b"MP4").unwrap();
    assert_eq!(Ending::from_bytes(ending.bytes()), Some(ending));
    for bytes in [*b"MP4\0\0\0\0\0\0\0\0\0", *b"mp4\0x\0\0\0\0\0\0\0", [0; 12]] {
        assert_eq!(Ending::from_bytes(bytes), None);
    }
}

#[test]
fn a_list_has_one_form_and_never_names_files_of_the_system() {
    let list = Opens::parse(b"mp4 wav y4m").unwrap();
    assert_eq!(list.iter().collect::<Vec<_>>(), ["mp4", "wav", "y4m"]);
    assert!(list.contains(Ending::of(b"a.WAV").unwrap()));
    assert!(!list.contains(Ending::of(b"a.mp").unwrap()));
    assert!(!list.contains(Ending::of(b"a.mp42").unwrap()));
    for bad in [
        &b""[..],
        b" mp4",
        b"mp4 ",
        b"mp4  wav",
        b"wav mp4",
        b"mp4 mp4",
        b"MP4",
        b".mp4",
        b"mp4\0",
        b"abcdefghijklm",
        b"\xff",
    ] {
        assert_eq!(Opens::parse(bad), Err(Error::Manifest), "{bad:?}");
    }
    for ending in SYSTEM {
        assert_eq!(Opens::parse(ending.as_bytes()), Err(Error::Manifest));
    }
    assert_eq!(Opens::parse(&[b'a'; MAX_BYTES + 1]), Err(Error::Limit));
    assert!(Opens::NONE.is_empty() && Opens::NONE.iter().next().is_none());
}
