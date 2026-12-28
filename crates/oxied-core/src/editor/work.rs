//! What takes a thread: searching, and changes to more than a few places. The
//! work waits in the queue like a key, so what is typed after it comes after
//! it; only scrolling goes on meanwhile.

use super::*;
use crate::find::{Finder, Text};
use crate::ops::{self, Op, Outcome, Sel, Setup};

#[derive(Debug, Clone)]
pub enum Job {
    /// With `true` the user is asked first, once the number of changes is
    /// known, see [`Editor::ready`].
    Op(Arc<Op>, bool),
    /// Selects the next match, or with `back` the one before.
    Find { finder: Arc<Finder>, back: bool },
    /// Selects all matches.
    Every(Arc<Finder>),
    /// Selects the next match, too; with `skip` instead of the last one.
    Add { finder: Arc<Finder>, skip: bool },
}

impl Job {
    /// Where the search starts in a file whose text starts here.
    fn start(&self, text: u64) -> u64 {
        match self {
            Job::Find { finder, .. } | Job::Every(finder) | Job::Add { finder, .. } => {
                finder.start(text)
            }
            Job::Op(..) => text,
        }
    }

    fn edits(&self) -> bool {
        matches!(self, Job::Op(..))
    }
}

pub(super) enum Fruit {
    Edits(Outcome),
    Found(Option<Range<u64>>, bool),
    /// The first ones, and how many there are.
    Every(Vec<Range<u64>>, u64),
}

/// A job at work.
pub(super) struct Work {
    progress: Arc<Progress>,
    result: Arc<Mutex<Option<Result<Fruit, String>>>>,
    /// What the user is asked about.
    ready: Option<Outcome>,
}

impl Work {
    pub(super) fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

/// Everything that the thread needs.
struct Order {
    job: Job,
    snapshot: Snapshot,
    setup: Setup,
    sels: Vec<Sel>,
    scope: Option<Range<u64>>,
}

impl Order {
    fn run(&self, progress: &Progress) -> Result<Fruit, String> {
        let text = Text {
            source: &self.snapshot,
            encoding: self.setup.encoding,
            start: self.setup.start,
            progress,
        };
        let told = |error: io::Error| error.to_string();
        let all = self
            .scope
            .clone()
            .unwrap_or(self.job.start(self.setup.start)..self.snapshot.len());
        let main = self.sels[self.sels.len() - 1].range();
        match &self.job {
            Job::Op(op, _) => {
                let scoped = matches!(
                    **op,
                    Op::Replace {
                        selected: true,
                        one: false,
                        ..
                    }
                );
                let sels = match &self.scope {
                    Some(scope) if scoped => {
                        vec![Sel {
                            anchor: scope.start,
                            caret: scope.end,
                            pad: 0,
                        }]
                    }
                    _ => self.sels.clone(),
                };
                ops::run(&self.snapshot, self.setup, op, &sels, progress).map(Fruit::Edits)
            }
            Job::Find {
                finder,
                back: false,
            } => {
                let from = main.end.clamp(all.start, all.end);
                let mut found = finder.next(&text, from..all.end).map_err(told)?;
                if found.as_ref().is_some_and(|hit| *hit == main) {
                    // An empty one, where the caret is.
                    let next = text.after(from).map_err(told)?;
                    found = if next > from {
                        finder.next(&text, next..all.end).map_err(told)?
                    } else {
                        None
                    };
                }
                let wrapped = found.is_none();
                if wrapped {
                    found = finder.next(&text, all).map_err(told)?;
                }
                Ok(Fruit::Found(found, wrapped))
            }
            Job::Find { finder, back: true } => {
                let to = main.start.clamp(all.start, all.end);
                let mut found = finder.last(&text, all.start..to).map_err(told)?;
                if found.as_ref().is_some_and(|hit| *hit == main) {
                    found = match to.checked_sub(1).filter(|to| *to >= all.start) {
                        Some(to) => finder.last(&text, all.start..to).map_err(told)?,
                        None => None,
                    };
                }
                let wrapped = found.is_none();
                if wrapped {
                    found = finder.last(&text, all).map_err(told)?;
                }
                Ok(Fruit::Found(found, wrapped))
            }
            Job::Every(finder) => {
                let (mut hits, mut count) = (Vec::new(), 0);
                let found = finder.each(&text, all, |hit| {
                    count += 1;
                    if hits.len() < tuning::get().most_selections {
                        hits.push(hit);
                    }
                    true
                });
                found.map_err(told)?;
                Ok(Fruit::Every(hits, count))
            }
            Job::Add { finder, .. } => {
                let taken = |hit: &Range<u64>| self.sels.iter().any(|sel| sel.range() == *hit);
                let mut from = main.end;
                let mut wrapped = false;
                // Every selection can be in the way once.
                for _ in 0..=2 * self.sels.len() {
                    let to = if wrapped { main.start } else { all.end };
                    match finder.next(&text, from..to).map_err(told)? {
                        Some(hit) if taken(&hit) || hit.is_empty() => {
                            from = hit.end.max(text.after(hit.start).map_err(told)?);
                        }
                        Some(hit) => return Ok(Fruit::Found(Some(hit), wrapped)),
                        None if wrapped => break,
                        None => (wrapped, from) = (true, all.start),
                    }
                }
                Ok(Fruit::Found(None, true))
            }
        }
    }
}

impl Editor {
    /// Puts a job in the queue.
    pub fn start(&mut self, job: Job) {
        if job.edits()
            && let Some(why) = self.refusal()
        {
            self.note = Some(why.into());
            return;
        }
        self.line = None;
        self.note = None;
        self.queue.push_back(Task::Job(job));
        self.run();
    }

    /// Bytes that a job has looked at, while there is one that takes time.
    pub fn working(&self) -> Option<u64> {
        let work = self.work.as_ref().filter(|work| work.ready.is_none())?;
        Some(work.progress.done.load(Ordering::Relaxed))
    }

    /// How many places a job would change, if it waits for a yes.
    pub fn ready(&self) -> Option<u64> {
        Some(self.work.as_ref()?.ready.as_ref()?.count)
    }

    /// The answer to that.
    pub fn answer(&mut self, yes: bool) {
        let Some(outcome) = self.work.as_mut().and_then(|work| work.ready.take()) else {
            return;
        };
        self.work = None;
        // Something may be before it, to scroll.
        let job = |task: &Task| matches!(task, Task::Job(_));
        if let Some(at) = self.queue.iter().position(job) {
            self.queue.remove(at);
        }
        if yes {
            self.take_edits(outcome);
        }
        self.run();
    }

    /// Stops the job that runs now, and drops those behind it. `false` when
    /// there is none.
    pub fn stop(&mut self) -> bool {
        let Some(work) = &self.work else { return false };
        work.cancel();
        self.work = None;
        self.queue.retain(|task| !matches!(task, Task::Job(_)));
        self.note = Some("Stopped; nothing was changed".into());
        self.run();
        true
    }

    /// Only these bytes are searched; `None`: all.
    pub fn set_scope(&mut self, scope: Option<Range<u64>>) {
        self.scope = scope;
    }

    pub fn scope(&self) -> Option<Range<u64>> {
        self.scope.clone()
    }

    /// What is marked in both views wherever it is on screen.
    pub fn set_marked(&mut self, finder: Option<Arc<Finder>>) {
        self.marked = finder;
    }

    /// Whether matches are marked.
    pub fn marks_found(&self) -> bool {
        self.marked.is_some()
    }

    pub fn setup(&self) -> Setup {
        Setup {
            encoding: self.encoding,
            start: self.start,
            line_break: self.line_break,
            tab: self.tab,
            spaces: self.spaces,
        }
    }

    /// Whether the job at the front of the queue is over.
    pub(super) fn work_on(&mut self, job: &Job) -> bool {
        if let Some(work) = &mut self.work {
            if work.ready.is_some() {
                return false;
            }
            let slot = work.result.clone();
            let done = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            let Some(done) = done else { return false };
            if let (Ok(Fruit::Edits(outcome)), Job::Op(_, true)) = (&done, job)
                && outcome.count > 0
            {
                if let Ok(Fruit::Edits(outcome)) = done {
                    work.ready = Some(outcome);
                }
                return false;
            }
            self.work = None;
            // The job is off the queue before what it did is shown.
            self.queue.pop_front();
            match done {
                Ok(fruit) => self.take_fruit(job, fruit),
                Err(why) => self.note = Some(format!("Not done: {why}")),
            }
            return true;
        }
        let order = Order {
            job: job.clone(),
            snapshot: self.doc.snapshot(),
            setup: self.setup(),
            sels: self.sels(),
            scope: self.scope.clone(),
        };
        let progress = Arc::new(Progress::default());
        let result = Arc::new(Mutex::new(None));
        let (theirs, slot, wake) = (progress.clone(), result.clone(), self.host.wake.clone());
        let work = move || {
            let done = order.run(&theirs);
            if !theirs.cancel.load(Ordering::Relaxed) {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
                wake();
            }
        };
        match thread::Builder::new().name("job".into()).spawn(work) {
            Ok(_) => {
                self.work = Some(Work {
                    progress,
                    result,
                    ready: None,
                });
                false
            }
            Err(error) => {
                self.queue.pop_front();
                self.note = Some(format!("Not done: {error}"));
                true
            }
        }
    }

    fn take_edits(&mut self, outcome: Outcome) {
        let before: Arc<[Sel]> = self.sels().into();
        let Some(last) = outcome.sels.last().copied() else {
            return;
        };
        let marks = (
            (self.place.caret, self.place.anchor),
            (last.caret, last.anchor),
        );
        if outcome.edits.is_empty() {
            self.note = outcome.note.or(Some("There was nothing to change".into()));
            return;
        }
        let changes = self.doc.replace(outcome.edits, Kind::Alone, marks);
        self.changed(&changes);
        self.set_sels(outcome.sels);
        self.doc.keep_sels(before, self.sels().into());
        self.past.clear();
        self.note = outcome.note;
        self.changes = outcome.count;
        self.queue
            .push_front(Task::View(self.focus, Command::Renew));
    }

    fn take_fruit(&mut self, job: &Job, fruit: Fruit) {
        let pick = |hit: Range<u64>| Sel {
            anchor: hit.start,
            caret: hit.end,
            pad: 0,
        };
        match (fruit, job) {
            (Fruit::Edits(outcome), _) => self.take_edits(outcome),
            (Fruit::Every(hits, count), _) if hits.is_empty() => {
                debug_assert_eq!(count, 0);
                self.note = Some("No match".into());
            }
            (Fruit::Every(hits, count), _) => {
                self.past.push(self.sels());
                let past = std::mem::take(&mut self.past);
                self.set_sels(hits.into_iter().map(pick).collect());
                self.past = past;
                self.note = Some(if count > tuning::get().most_selections as u64 {
                    format!(
                        "Only the first {} of {} are selected",
                        tuning::get().most_selections,
                        matches(count)
                    )
                } else {
                    format!("{} selected", matches(count))
                });
                self.queue
                    .push_front(Task::View(self.focus, Command::Reveal));
            }
            (Fruit::Found(None, _), Job::Add { .. }) => {
                self.note = Some("There is no other match".into());
            }
            (Fruit::Found(None, _), _) => {
                self.note = Some(format!("{}: no match", self.where_to()));
            }
            (Fruit::Found(Some(hit), wrapped), Job::Add { skip, .. }) => {
                let mut sels = self.sels();
                self.past.push(sels.clone());
                if *skip {
                    sels.pop();
                }
                sels.push(pick(hit));
                let past = std::mem::take(&mut self.past);
                self.set_sels(sels);
                self.past = past;
                self.note = wrapped.then(|| "Went on at the start".into());
                self.queue
                    .push_front(Task::View(self.focus, Command::Reveal));
            }
            (Fruit::Found(Some(hit), wrapped), job) => {
                let back = matches!(job, Job::Find { back: true, .. });
                self.doc.close_step();
                self.set_sels(vec![pick(hit)]);
                self.past.clear();
                self.place.goal = None;
                self.place.half = None;
                self.note = wrapped.then(|| {
                    if back {
                        "Went on at the end"
                    } else {
                        "Went on at the start"
                    }
                    .into()
                });
                self.queue.push_front(Task::View(self.focus, Command::Show));
            }
        }
    }

    fn where_to(&self) -> &'static str {
        if self.scope.is_some() {
            "In the selection"
        } else {
            "In the file"
        }
    }

    /// How many places the last operation changed.
    pub fn take_changes(&mut self) -> u64 {
        std::mem::take(&mut self.changes)
    }

    /// The matches of what is searched for in the rows of a frame.
    pub(super) fn hits(&self, from: u64, to: u64) -> Vec<Range<u64>> {
        let Some(finder) = &self.marked else {
            return Vec::new();
        };
        // A match may start a little before the first row.
        let low = from.saturating_sub(1024).max(finder.start(self.start));
        let low = match finder.raw() {
            Some(_) => low,
            None => self.layout().character(&self.doc, low).unwrap_or(from),
        };
        let to = to.min(from + tuning::get().marks).min(self.len());
        let high = (to + 1024).min(self.len());
        let Ok(bytes) = self.doc.read(low, high.saturating_sub(low) as usize) else {
            return Vec::new();
        };
        let (progress, source) = (Progress::default(), crate::source::Memory(bytes));
        let text = Text {
            source: &source,
            encoding: self.encoding,
            start: 0,
            progress: &progress,
        };
        let mut hits = Vec::new();
        let _ = finder.each(&text, 0..u64::MAX, |hit| {
            let hit = low + hit.start..low + hit.end;
            if hit.end > from && !hit.is_empty() && hit.start < to {
                hits.push(hit);
            }
            hits.len() < tuning::get().most_marks
        });
        hits
    }
}

fn matches(count: u64) -> String {
    match count {
        1 => "1 match".into(),
        _ => format!("{count} matches"),
    }
}
