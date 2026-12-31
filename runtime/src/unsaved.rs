//! Work that would be gone with its program: it is in no file yet, or the person
//! should say what happens to it. A window that has some says so with
//! [`unsaved`](crate::hosted::WindowApplication::unsaved), and the system asks it before that window closes,
//! before the computer stops and before the person logs out. Nobody asks a program
//! that has none, and one that does not answer is not waited for.
#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
use crate::hosted::WindowApplication;

pub const SYSCALL: u64 = 443;
/// In rdi.
pub mod op {
    /// Whether there is such work, in rsi.
    pub const HOLD: u64 = 1;
    /// What the system wants to know now: zero, [`super::CLOSE`] or a larger number,
    /// which belongs to the answer.
    pub const QUESTION: u64 = 2;
    /// That number, and whether the program can end now.
    pub const ANSWER: u64 = 3;
    /// Only for the shell: the person closes the window of the process in rsi. One
    /// when it may go, zero when its program was asked.
    pub const MAY_CLOSE: u64 = 4;
}
/// The person closes the window. Told once.
pub const CLOSE: u64 = 1;

/// How long the end of a session waits for programs that cannot end yet.
pub const LIMIT_MS: u64 = 5_000;
/// A program that has not looked at the question for so long does not get another one.
pub const PATIENCE_MS: u64 = 3_000;
/// So many presses on the close button in [`INSIST_MS`] close the window, whatever its
/// program says. Two of them that are nearer than [`APART_MS`] count as one.
pub const PRESSES: u8 = 3;
pub const INSIST_MS: u64 = 10_000;
pub const APART_MS: u64 = 500;

/// How often a window with unsaved work looks whether it was asked.
#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
pub(crate) const LOOK_US: u64 = 200_000;

/// The shell asks whether the window of this process may close now.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn may_close(owner: u64) -> bool {
    // SAFETY: no pointers.
    let result = unsafe { crate::raw::syscall(SYSCALL, [op::MAY_CLOSE, owner, 0, 0, 0]) };
    // Without an answer the window closes as it always did.
    result != 0
}

/// What one look at the question came to.
#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Same,
    /// The program was asked, so its window may look different.
    Asked,
    /// The program is done with its window.
    Closes,
}
/// The part of the window loop for this. `told` is what the system knows, and `call`
/// makes the system call.
#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
pub(crate) fn turn(
    app: &mut impl WindowApplication,
    told: &mut bool,
    mut call: impl FnMut([u64; 3]) -> u64,
) -> Turn {
    let holds = app.unsaved();
    if holds != *told && call([op::HOLD, u64::from(holds), 0]) == 0 {
        *told = holds;
    }
    let question = if *told { call([op::QUESTION, 0, 0]) } else { 0 };
    match question {
        CLOSE => app.asked_to_close(),
        // Zero, or a refusal.
        number if number as i64 <= 0 => {}
        number => {
            let ready = app.prepare_shutdown();
            let _ = call([op::ANSWER, number, u64::from(ready)]);
        }
    }
    if app.closes() {
        Turn::Closes
    } else if question as i64 > 0 {
        Turn::Asked
    } else {
        Turn::Same
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    #[derive(Default)]
    struct App {
        work: bool,
        ready: bool,
        asked: u8,
        closes: bool,
    }
    impl WindowApplication for App {
        fn new() -> Self {
            Self::default()
        }
        fn event(&mut self, _: &osaiku_ui::input::Event) -> bool {
            false
        }
        fn render(&mut self, _: &mut [u8]) -> Result<usize, osaiku_ui::Error> {
            Ok(0)
        }
        fn prepare_shutdown(&mut self) -> bool {
            self.ready
        }
        fn unsaved(&self) -> bool {
            self.work
        }
        fn asked_to_close(&mut self) {
            self.asked += 1;
        }
        fn closes(&self) -> bool {
            self.closes
        }
    }
    /// One turn with this question, and what was said to the system.
    fn look(app: &mut App, told: &mut bool, question: u64) -> (Turn, Vec<[u64; 3]>) {
        let mut said = Vec::new();
        let turn = turn(app, told, |call| {
            said.push(call);
            if call[0] == op::QUESTION {
                question
            } else {
                0
            }
        });
        (turn, said)
    }

    #[test]
    fn only_a_program_with_unsaved_work_is_asked() {
        let (mut app, mut told) = (App::default(), false);
        assert_eq!(look(&mut app, &mut told, CLOSE), (Turn::Same, Vec::new()));
        app.work = true;
        let (turn, said) = look(&mut app, &mut told, CLOSE);
        assert_eq!((turn, app.asked), (Turn::Asked, 1));
        assert_eq!(said, [[op::HOLD, 1, 0], [op::QUESTION, 0, 0]]);
        // The system knows it by now, and has nothing to ask.
        let (turn, said) = look(&mut app, &mut told, 0);
        assert_eq!((turn, said.len(), app.asked), (Turn::Same, 1, 1));
        app.work = false;
        assert_eq!(
            look(&mut app, &mut told, 9).1,
            [[op::HOLD, 0, 0]],
            "a program that has saved everything has nothing to answer"
        );
    }
    #[test]
    fn the_end_of_the_session_is_answered_and_asked_again() {
        let (mut app, mut told) = (App::default(), true);
        app.work = true;
        let answer = |ready| [[op::QUESTION, 0, 0], [op::ANSWER, 7, ready]];
        assert_eq!(look(&mut app, &mut told, 7).1, answer(0));
        app.ready = true;
        assert_eq!(look(&mut app, &mut told, 7).1, answer(1));
        assert_eq!(app.asked, 0);
        app.closes = true;
        assert_eq!(look(&mut app, &mut told, 0).0, Turn::Closes);
    }
    #[test]
    fn a_refusal_of_the_system_is_no_question() {
        let (mut app, mut told) = (App::default(), false);
        app.work = true;
        let refused = turn(&mut app, &mut told, |_| -3i64 as u64);
        // It was not heard, so the next turn says it again.
        assert_eq!((refused, told, app.asked), (Turn::Same, false, 0));
        told = true;
        let refused = turn(&mut app, &mut told, |_| -3i64 as u64);
        assert_eq!((refused, app.asked), (Turn::Same, 0));
    }
}
