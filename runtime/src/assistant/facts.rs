//! Questions that the system itself answers, without a model, and the records
//! of numbers that such an answer is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Resources,
    Programs,
    Errors,
}

/// Words that may stand in any of the questions, in Polish and English.
const COMMON: &str = " a co czy i ile jaka jaki jakie jakich jest ktore lista liste mam mamy masz mi na obecnie pokaz podaj \
 prosze sa sprawdz system systemie systemu teraz tym w wymien wyswietl komputer komputera komputerze \
 laptop laptopa laptopie moim osaiku \
 and are at computer currently do does have how in is laptop list many me much my now of on please show \
 tell the there this what which you ";
/// What each question is about, and the words that go with that alone.
const SUBJECTS: [(Fact, &str, &str); 3] = [
    (
        Fact::Resources,
        " pamiec pamieci pamiecia ram ramu zasob zasoby zasobow zasobach memory resources ",
        " calkowita calej dostepna dostepne dostepnego dostepnej operacyjna operacyjnej stan uzycie uzywane \
 uzywanej wolna wolne wolnego wolnej zajeta zajete zajetego zajetej zuzycie \
 available free left total usage used ",
    ),
    (
        Fact::Programs,
        " aplikacja aplikacje aplikacji okna okien program programow programy apps applications programs windows ",
        " dostepne dostepnych dzialaja otwarte otwartych uruchomione uruchomionych wlaczone zainstalowane \
 zainstalowanych available installed open opened running ",
    ),
    (
        Fact::Errors,
        " awaria awarie awarii blad bledach bledow bledy problem problemach problemow problemy \
 crashes errors failures faults problems ",
        " byl byla bylo byly opisz ostatni ostatnia ostatnich ostatnie wyjasnij wystapil wystapila \
 wystapilo wystapily zapisane zapisanych describe explain happened last latest recent recorded were ",
    ),
];
/// A question with more words than these is a conversation.
const WORDS: usize = 12;
const WORD_BYTES: usize = 24;

fn plain(c: char) -> char {
    match c {
        'ą' => 'a',
        'ć' => 'c',
        'ę' => 'e',
        'ł' => 'l',
        'ń' => 'n',
        'ó' => 'o',
        'ś' => 's',
        'ź' | 'ż' => 'z',
        c => c,
    }
}
/// The word between two spaces, as the lists have it. A sign in it that is not
/// a letter makes it a word that no list has.
fn listed<'a>(word: &str, out: &'a mut [u8; WORD_BYTES]) -> Option<&'a str> {
    let mut length = 1;
    out[0] = b' ';
    for c in word.chars().flat_map(char::to_lowercase).map(plain) {
        if !c.is_ascii_lowercase() || length + 2 > WORD_BYTES {
            return None;
        }
        out[length] = c as u8;
        length += 1;
    }
    out[length] = b' ';
    core::str::from_utf8(&out[..=length])
        .ok()
        .filter(|w| w.len() > 2)
}
/// The fact that a person asks for, and nothing else.
///
/// Every word has to be a known one. A quotation, a denial, a file name or one
/// more thought in the sentence is therefore left to the model. Words of a
/// window, a file or a model never come here: only what the person has typed.
pub fn asked(sentence: &str) -> Option<Fact> {
    let sentence = sentence.trim();
    match sentence {
        "/zasoby" | "/resources" => return Some(Fact::Resources),
        "/programy" | "/programs" => return Some(Fact::Programs),
        "/błędy" | "/bledy" | "/errors" | "/diagnostics" => return Some(Fact::Errors),
        _ if named(sentence).is_some() => return Some(Fact::Programs),
        _ => {}
    }
    let sentence = sentence.trim_end_matches(['?', '.', '!', ' ']);
    if sentence.contains('\n') {
        return None;
    }
    let mut left = [true; SUBJECTS.len()];
    let mut named = [false; SUBJECTS.len()];
    let mut words = 0;
    for word in sentence.split([' ', '\t']).filter(|w| !w.is_empty()) {
        words += 1;
        let mut buffer = [0; WORD_BYTES];
        let word = listed(word.strip_suffix(',').unwrap_or(word), &mut buffer)?;
        for (i, (_, subject, about)) in SUBJECTS.iter().enumerate() {
            named[i] |= subject.contains(word);
            left[i] &= subject.contains(word) || about.contains(word) || COMMON.contains(word);
        }
    }
    let mut found = SUBJECTS
        .iter()
        .enumerate()
        .filter(|(i, _)| left[*i] && named[*i])
        .map(|(_, s)| s.0);
    let fact = found.next()?;
    (words <= WORDS && found.next().is_none()).then_some(fact)
}

/// The program that a person asks about with `/program NAME`.
pub fn named(sentence: &str) -> Option<&str> {
    let (command, name) = sentence.trim().split_once(' ')?;
    let known = ["/program", "/programy", "/programs"].contains(&command);
    Some(name.trim()).filter(|name| known && !name.is_empty())
}
/// How well the name of a program fits what the person has typed. Capitals and
/// Polish marks do not matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Not,
    /// Somewhere in the name, at the beginning of a word.
    Word,
    Beginning,
    Whole,
}
pub fn fit(name: &str, typed: &str) -> Fit {
    fn folded(text: &str) -> impl Iterator<Item = char> + Clone + '_ {
        text.chars().flat_map(char::to_lowercase).map(plain)
    }
    let begins = |name: &str| {
        let mut name = folded(name);
        folded(typed)
            .all(|c| name.next() == Some(c))
            .then(|| name.next().is_none())
    };
    if typed.trim().is_empty() {
        return Fit::Not;
    }
    match begins(name) {
        Some(true) => return Fit::Whole,
        Some(false) => return Fit::Beginning,
        None => {}
    }
    let later = name.match_indices(' ').map(|(i, _)| &name[i + 1..]);
    match later.into_iter().any(|rest| begins(rest).is_some()) {
        true => Fit::Word,
        false => Fit::Not,
    }
}

/// One line of an answer: what it is about and its numbers, `name a=1 b=2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record<'a> {
    pub name: &'a str,
    numbers: &'a str,
}
impl Record<'_> {
    pub fn number(&self, name: &str) -> Option<u64> {
        self.numbers
            .split(' ')
            .filter_map(|field| field.split_once('='))
            .find(|(key, _)| *key == name)
            .and_then(|(_, number)| number.parse().ok())
    }
}
pub fn records(answer: &str) -> impl Iterator<Item = Record<'_>> {
    answer.lines().map(|line| {
        let (name, numbers) = line.split_once(' ').unwrap_or((line, ""));
        Record { name, numbers }
    })
}
