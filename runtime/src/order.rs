//! The order of a list: that of names, the same in every program, and that of
//! files by the column a person presses.
use core::cmp::Ordering;

/// The order in which people read names. Capitals count as small letters, a
/// letter with a mark stands right after the one without it, and a number in a
/// name counts as a number: "Scan 2" before "Scan 10". Only equal texts are
/// equal, so a list has one order in every language.
pub fn names(a: &str, b: &str) -> Ordering {
    natural(a, b).then_with(|| a.cmp(b))
}
/// Natural order before the caller breaks ties in spelling.
pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let (mut one, mut two) = (a, b);
    loop {
        let (Some(x), Some(y)) = (one.chars().next(), two.chars().next()) else {
            return one.len().cmp(&two.len());
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (x, y) = (number(&mut one), number(&mut two));
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            (one, two) = (&one[x.len_utf8()..], &two[y.len_utf8()..]);
            place(x).cmp(&place(y))
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}
/// Takes the number a name goes on with: its digits without leading zeros, so
/// the longer one is the larger.
fn number<'a>(name: &mut &'a str) -> &'a str {
    let end = name.bytes().take_while(u8::is_ascii_digit).count();
    let (digits, rest) = name.split_at(end);
    *name = rest;
    digits.trim_start_matches('0')
}
/// Letters that do not stand where Unicode has them: each belongs right after
/// the first of its row, in the order of the row.
const MARKED: &[&str] = &[
    "aàáâãäåæāăą",
    "cçćĉċč",
    "dďđð",
    "eèéêëēĕėęě",
    "gĝğġģ",
    "hĥħ",
    "iìíîïĩīĭįı",
    "jĵ",
    "kķ",
    "lĺļľŀł",
    "nñńņň",
    "oòóôõöøōŏőœ",
    "rŕŗř",
    "sśŝşšșß",
    "tţťțþ",
    "uùúûüũūŭůűų",
    "wŵ",
    "yýŷÿ",
    "zźżž",
    "αά",
    "εέ",
    "ηή",
    "ιίϊΐ",
    "οό",
    "σς",
    "υύϋΰ",
    "ωώ",
    "гґѓ",
    "дђ",
    "еёє",
    "зѕ",
    "иіїй",
    "кќ",
    "лљ",
    "нњ",
    "тћ",
    "чџ",
];
fn place(c: char) -> (char, u8) {
    if c.is_ascii() {
        return (c.to_ascii_lowercase(), 0);
    }
    let c = c.to_lowercase().next().unwrap_or(c);
    // Greek and Russian letters without a mark stand in order already.
    if c > 'ґ' || matches!(c, 'α'..='ω' | 'а'..='я' if !matches!(c, 'ς' | 'й')) {
        return (c, 0);
    }
    MARKED
        .iter()
        .find_map(|row| {
            let at = row.chars().position(|marked| marked == c)?;
            Some((row.chars().next()?, at as u8))
        })
        .unwrap_or((c, 0))
}

/// The columns of a list of files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Column {
    #[default]
    Name,
    Kind,
    Size,
    Modified,
}
/// What follows the name of a column in its heading: the way the list goes, for
/// the one column that orders it.
pub const fn arrow(chosen: bool, down: bool) -> &'static str {
    match (chosen, down) {
        (false, _) => "",
        (true, false) => " ↑",
        (true, true) => " ↓",
    }
}
/// How a list of files stands. A new one begins with the names from A on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Files {
    pub column: Column,
    /// From the last name, the largest size or the newest date on.
    pub down: bool,
}
/// One file, as the list shows it.
#[derive(Clone, Copy, Debug)]
pub struct File<'a> {
    pub folder: bool,
    pub name: &'a str,
    pub kind: &'a str,
    /// Missing while unknown, and of a folder.
    pub size: Option<u64>,
    pub modified: Option<i64>,
}
impl Files {
    /// The heading of a column was pressed. The same one again turns the list
    /// around. Sizes and dates begin with what is looked for most often: the
    /// largest and the newest.
    pub fn press(&mut self, column: Column) {
        *self = Self {
            column,
            down: if self.column == column {
                !self.down
            } else {
                matches!(column, Column::Size | Column::Modified)
            },
        };
    }
    /// The word that names this order in a system call.
    pub fn word(self) -> u64 {
        self.column as u64 | u64::from(self.down) << 2
    }
    pub fn from_word(word: u64) -> Option<Self> {
        let column = match word & 3 {
            0 => Column::Name,
            1 => Column::Kind,
            2 => Column::Size,
            _ => Column::Modified,
        };
        (word < 8).then_some(Self {
            column,
            down: word & 4 != 0,
        })
    }
    /// Folders come first either way. What has no size or date comes last, and
    /// what is alike stands by name.
    pub fn compare(self, a: &File<'_>, b: &File<'_>) -> Ordering {
        let turned = |order: Ordering| if self.down { order.reverse() } else { order };
        let known = |a: Option<i128>, b: Option<i128>| match (a, b) {
            (Some(a), Some(b)) => turned(a.cmp(&b)),
            _ => b.is_some().cmp(&a.is_some()),
        };
        let by_name = || names(a.name, b.name);
        b.folder.cmp(&a.folder).then_with(|| match self.column {
            Column::Name => turned(by_name()),
            Column::Kind => turned(names(a.kind, b.kind)).then_with(by_name),
            Column::Size => {
                known(a.size.map(i128::from), b.size.map(i128::from)).then_with(by_name)
            }
            Column::Modified => {
                known(a.modified.map(i128::from), b.modified.map(i128::from)).then_with(by_name)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{format, string::String, vec::Vec};

    #[test]
    fn names_stand_as_people_read_them() {
        let sorted = [
            "",
            "1 stycznia",
            "007",
            "7",
            "20 lat",
            "100",
            "a",
            "Akta",
            "Ą",
            "ąkademia",
            "Bilans",
            "Lista",
            "Łącza",
            "Motywy",
            "R9",
            "R10",
            "Scan 2.png",
            "scan 2a.png",
            "Scan 10.png",
            "Zegar",
            "Źródła",
            "Żaglówka",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(names(a, b), i.cmp(&j), "{a:?} {b:?}");
            }
        }
        // Alike to a reader, and still in one order.
        assert_eq!(names("Raport", "raport"), Ordering::Less);
        assert_eq!(names("raport", "raport"), Ordering::Equal);
        // A number longer than any integer.
        let long = "9".repeat(60);
        assert_eq!(names(&long, &format!("1{long}")), Ordering::Less);
    }

    #[test]
    fn letters_of_every_language_of_the_system_stand_in_their_place() {
        for words in [
            ["Cena", "Čas", "Dům"].as_slice(),
            &["Eis", "Öl", "Post", "Straße", "Süd", "Tür"],
            &["Говор", "Ґанок", "День", "Ельф", "Ёлка", "Єдність", "Жук"],
            &["Излаз", "Іній", "Їжак", "Йод", "Књига"],
            &["Άνοιξη", "Βιβλίο", "Έξοδος", "Ήχος"],
        ] {
            assert!(words.is_sorted_by(|a, b| names(a, b).is_lt()), "{words:?}");
        }
    }

    fn order(files: Files, list: &[File<'_>]) -> Vec<String> {
        let mut list = list.to_vec();
        list.sort_by(|a, b| files.compare(a, b));
        list.iter().map(|f| f.name.into()).collect()
    }

    #[test]
    fn each_column_orders_the_files_and_turns_around() {
        let file = |name, kind, size, modified| File {
            folder: kind == "Folder",
            name,
            kind,
            size,
            modified,
        };
        let list = [
            file("b.txt", "Text", Some(20), Some(5)),
            file("Zdjęcia", "Folder", None, Some(1)),
            file("c.png", "Image", None, None),
            file("a.txt", "Text", Some(300), Some(-7)),
            file("Akta", "Folder", None, Some(9)),
            file("d.png", "Image", Some(20), Some(5)),
        ];
        let mut files = Files::default();
        assert_eq!(files.word(), 0);
        let mut seen = |files: Files, expected: [&str; 6]| {
            assert_eq!(order(files, &list), expected, "{files:?}");
            assert_eq!(Files::from_word(files.word()), Some(files));
        };
        seen(
            files,
            ["Akta", "Zdjęcia", "a.txt", "b.txt", "c.png", "d.png"],
        );
        files.press(Column::Name);
        seen(
            files,
            ["Zdjęcia", "Akta", "d.png", "c.png", "b.txt", "a.txt"],
        );
        files.press(Column::Kind);
        seen(
            files,
            ["Akta", "Zdjęcia", "c.png", "d.png", "a.txt", "b.txt"],
        );
        files.press(Column::Kind);
        seen(
            files,
            ["Akta", "Zdjęcia", "a.txt", "b.txt", "c.png", "d.png"],
        );
        // The largest first, then the smallest; what has no size stays last.
        files.press(Column::Size);
        seen(
            files,
            ["Akta", "Zdjęcia", "a.txt", "b.txt", "d.png", "c.png"],
        );
        files.press(Column::Size);
        seen(
            files,
            ["Akta", "Zdjęcia", "b.txt", "d.png", "a.txt", "c.png"],
        );
        // The newest first.
        files.press(Column::Modified);
        seen(
            files,
            ["Akta", "Zdjęcia", "b.txt", "d.png", "a.txt", "c.png"],
        );
        files.press(Column::Modified);
        seen(
            files,
            ["Zdjęcia", "Akta", "a.txt", "b.txt", "d.png", "c.png"],
        );
        // Back to the names, from A on.
        files.press(Column::Name);
        assert_eq!(files, Files::default());
        assert_eq!(Files::from_word(8), None);
    }
}
