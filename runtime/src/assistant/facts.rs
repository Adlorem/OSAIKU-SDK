//! What the system itself answers, without a model, and the records of numbers
//! that such an answer is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Resources,
    Programs,
    Errors,
}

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
/// The fact that a person asks for with a command. The same words in a sentence
/// are no command: what a sentence is about, the small model finds out.
pub fn command(sentence: &str) -> Option<Fact> {
    match sentence.trim() {
        "/zasoby" | "/resources" => Some(Fact::Resources),
        "/programy" | "/programs" => Some(Fact::Programs),
        "/błędy" | "/bledy" | "/errors" | "/diagnostics" => Some(Fact::Errors),
        sentence => named(sentence).map(|_| Fact::Programs),
    }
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
