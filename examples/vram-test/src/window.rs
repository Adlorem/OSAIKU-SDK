use super::transfer::{Failure, Measurement, Phase, Run, COUNT, MEASURED_KIB, TOTAL, WINDOW};
use osaiku_runtime::{
    gpu_copy::{Error, Native},
    hosted::WindowApplication,
    monotonic_ms,
    packaged::PackagedView,
    window_buffer::PrivateBytes,
};
use osaiku_ui::{input, symbol, text_model::Text, Bindings, Identity, Value};

mod m {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}

static VIEW: PackagedView = PackagedView::new();
const TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/test.ui.bin"));

#[derive(Clone, Copy)]
enum Outcome {
    Ready,
    Running,
    Passed(Measurement),
    Cancelled,
    Failed(Failure),
    CloseError(Error),
}

pub struct App {
    accepted: [Identity; 2],
    focus: u32,
    active: Option<(Run<Native>, PrivateBytes)>,
    outcome: Outcome,
    done: usize,
    bytes: u32,
}

impl App {
    fn start(&mut self) -> Result<(), Failure> {
        let start = monotonic_ms().map_err(|_| Failure::Clock)?;
        // Keep the 4 KiB readback off the native thread stack and session page.
        let scratch = PrivateBytes::new(WINDOW).map_err(Failure::Memory)?;
        let run = Run::open(Native, start)?;
        self.active = Some((run, scratch));
        self.outcome = Outcome::Running;
        Ok(())
    }

    fn stop(&mut self, outcome: Outcome) {
        if let Some((mut run, _)) = self.active.take() {
            self.outcome = match run.stop() {
                Ok(()) => outcome,
                Err(error) => Outcome::CloseError(error),
            };
            self.focus = 0;
        }
    }

    // A user may grant access in Device Manager while the window stays
    // open. Never restart a test that obtained a queue or submitted a copy.
    fn can_start(&self) -> bool {
        matches!(
            self.outcome,
            Outcome::Ready | Outcome::Failed(Failure::Open(Error::Unavailable))
        )
    }

    fn stage(&self) -> &'static str {
        use Phase::*;
        match self.outcome {
            Outcome::Ready => m::READY,
            Outcome::Passed(_) => m::PASS,
            Outcome::Cancelled => m::CANCELLED,
            Outcome::Failed(Failure::Open(Error::Unavailable)) => m::NO_QUEUE,
            Outcome::Failed(Failure::Open(Error::PermissionDenied)) => m::DENIED,
            Outcome::Failed(_) | Outcome::CloseError(_) => m::FAILED,
            Outcome::Running => match self.active.as_ref().map(|(r, _)| r.phase) {
                Some(Alloc | Destination(_)) => m::ALLOC,
                Some(Upload(..)) => m::WRITE,
                Some(Submit(..) | Wait(..)) if self.done == 0 => m::WARMUP,
                Some(Submit(..) | Wait(..)) => m::COPY,
                Some(Read(..)) => m::READ,
                _ => m::FREE,
            },
        }
        .text()
    }
}

impl WindowApplication for App {
    fn new() -> Self {
        Self {
            accepted: [osaiku_ui::Action::EMPTY.target; 2],
            focus: 0,
            active: None,
            outcome: Outcome::Ready,
            done: 0,
            bytes: 0,
        }
    }

    fn submitted(&mut self, identity: Identity) {
        self.accepted = [identity, self.accepted[0]];
    }

    fn event(&mut self, event: &input::Event) -> bool {
        if event.target.owner == 0 || !self.accepted.contains(&event.target) {
            return false;
        }
        let start = event.element == symbol("start") && self.can_start();
        let cancel = event.element == symbol("cancel") && self.active.is_some();
        if !start && !cancel {
            return false;
        }
        if event.kind == input::FOCUS {
            self.focus = event.element;
            return true;
        }
        if event.kind != input::ACTIVATE || event.action != event.element {
            return false;
        }
        self.focus = 0;
        if start {
            if let Err(failure) = self.start() {
                self.outcome = Outcome::Failed(failure);
            }
        } else {
            self.stop(Outcome::Cancelled);
        }
        true
    }

    fn poll_interval_us(&self) -> Option<u64> {
        self.active.as_ref().map(|_| 8_000)
    }

    fn poll(&mut self) -> bool {
        let Some((run, scratch)) = self.active.as_mut() else {
            return false;
        };
        let before = run.phase;
        let result = monotonic_ms()
            .map_err(|_| Failure::Clock)
            .and_then(|now| run.poll(now, scratch.bytes_mut()));
        self.done = run.done;
        self.bytes = run.copied();
        match result {
            Ok(false) => {
                // Both phases have the same label. Avoid extra presentation
                // work in the client interval between submit and completion.
                return run.phase != before
                    && !matches!(
                        (before, run.phase),
                        (Phase::Submit(..), Phase::Wait(..))
                            | (Phase::Upload(..), Phase::Upload(..))
                            | (Phase::Read(..), Phase::Read(..))
                    );
            }
            Ok(true) => {
                self.outcome = run
                    .results()
                    .map(Outcome::Passed)
                    .unwrap_or(Outcome::Failed(Failure::Gpu(Error::Protocol)));
                self.active = None;
                self.focus = 0;
            }
            Err(failure) => self.stop(Outcome::Failed(failure)),
        }
        true
    }

    fn closing(&mut self) {
        self.stop(Outcome::Cancelled);
    }

    fn prepare_shutdown(&mut self) -> bool {
        self.closing();
        true
    }

    fn render(&mut self, output: &mut [u8]) -> Result<usize, osaiku_ui::Error> {
        let mut counts = Text::EMPTY;
        m::COUNTS
            .write(
                &mut counts,
                &[
                    format_args!("{}", self.done),
                    format_args!("{COUNT}"),
                    format_args!("{}", self.bytes / 1024),
                    format_args!("{}", TOTAL / 1024),
                ],
            )
            .map_err(|_| osaiku_ui::Error::Limit)?;
        let mut note = Text::EMPTY;
        match self.outcome {
            Outcome::Ready | Outcome::Failed(Failure::Open(Error::Unavailable)) => {
                m::NOTE.write(&mut note, &[])
            }
            Outcome::Failed(Failure::Open(Error::PermissionDenied)) => {
                m::PERMISSION.write(&mut note, &[])
            }
            Outcome::Running => m::SAMPLING.write(&mut note, &[]),
            Outcome::Passed(result) if result.ce_ns.is_none() || result.host_ms.is_none() => {
                m::INCOMPLETE.write(&mut note, &[])
            }
            Outcome::Passed(_) => m::CHECKED.write(&mut note, &[]),
            Outcome::Cancelled => m::CLOSE.write(&mut note, &[]),
            Outcome::Failed(Failure::Timeout) => m::TIMEOUT.write(&mut note, &[]),
            Outcome::Failed(Failure::Mismatch(i)) => {
                m::MISMATCH.write(&mut note, &[format_args!("{i}")])
            }
            Outcome::Failed(e) => m::ERROR.write(&mut note, &[format_args!("{e:?}")]),
            Outcome::CloseError(e) => m::CLOSING.write(&mut note, &[format_args!("{e:?}")]),
        }
        .map_err(|_| osaiku_ui::Error::Limit)?;
        let mut ce = Metric::empty(m::CE_HINT)?;
        let mut host = Metric::empty(m::HOST_HINT)?;
        if let Outcome::Passed(result) = self.outcome {
            ce.set(result.ce_kib_s(), result.ce_ns, m::NS)?;
            host.set(result.host_kib_s(), result.host_ms, m::MS)?;
        }
        let model = Model {
            ce,
            host,
            app: self,
            note: note.as_str(),
            counts: counts.as_str(),
        };
        VIEW.encode(TEMPLATE, &m::DOMAIN.localized(&model), self.focus, output)
    }
}

struct Metric {
    rate: Text,
    detail: Text,
}

impl Metric {
    fn empty(hint: osaiku_ui::language::Message) -> Result<Self, osaiku_ui::Error> {
        use core::fmt::Write;
        let mut metric = Self {
            rate: Text::EMPTY,
            detail: Text::EMPTY,
        };
        metric
            .rate
            .write_str("—")
            .map_err(|_| osaiku_ui::Error::Limit)?;
        hint.write(&mut metric.detail, &[])
            .map_err(|_| osaiku_ui::Error::Limit)?;
        Ok(metric)
    }

    fn set(
        &mut self,
        rate: Option<u64>,
        time: Option<u64>,
        units: osaiku_ui::language::Message,
    ) -> Result<(), osaiku_ui::Error> {
        self.rate.clear();
        let (Some(rate), Some(time)) = (rate, time) else {
            return m::NO_RATE
                .write(&mut self.rate, &[])
                .map_err(|_| osaiku_ui::Error::Limit);
        };
        if rate == 0 {
            m::SLOW.write(&mut self.rate, &[])
        } else {
            m::RATE.write(&mut self.rate, &[format_args!("{rate}")])
        }
        .map_err(|_| osaiku_ui::Error::Limit)?;
        self.detail.clear();
        units
            .write(
                &mut self.detail,
                &[format_args!("{MEASURED_KIB}"), format_args!("{time}")],
            )
            .map_err(|_| osaiku_ui::Error::Limit)
    }
}

struct Model<'a> {
    app: &'a App,
    ce: Metric,
    host: Metric,
    note: &'a str,
    counts: &'a str,
}

impl Bindings for Model<'_> {
    fn get(&self, name: u32) -> Option<Value<'_>> {
        Some(if name == symbol("title") {
            Value::Text(m::APP_LABEL.text())
        } else if name == symbol("ce-rate") {
            Value::Text(self.ce.rate.as_str())
        } else if name == symbol("ce-detail") {
            Value::Text(self.ce.detail.as_str())
        } else if name == symbol("host-rate") {
            Value::Text(self.host.rate.as_str())
        } else if name == symbol("host-detail") {
            Value::Text(self.host.detail.as_str())
        } else if name == symbol("stage") {
            Value::Text(self.app.stage())
        } else if name == symbol("counts") {
            Value::Text(self.counts)
        } else if name == symbol("note") {
            Value::Text(self.note)
        } else if name == symbol("locked") {
            Value::Bool(!self.app.can_start())
        } else if name == symbol("inactive") {
            Value::Bool(self.app.active.is_none())
        } else if name == symbol("progress") {
            Value::Percent(Some((10_000 * self.app.bytes / TOTAL) as u16))
        } else {
            return None;
        })
    }
}
