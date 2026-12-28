//! Saving, and bringing back tabs with their changes after a restart.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use oxied_core::document::Moved;
use oxied_core::editor::Input;
use oxied_core::patch::{self, Pending, State as Patched};
use oxied_core::pieces::{ORIGINAL, Piece};
use oxied_core::recovery::{self, Name, Recorder, Recovered, Trouble};
use oxied_core::save::{self, Failure, Saved};
use oxied_core::session::{Entry, Session};
use oxied_core::source::{Folders, Memory, OnDisk, Progress, Source};
use oxied_core::tabs::{Opened, Tab, TabId};
use oxied_core::{APP_NAME, metrics, text};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::strip::Closed;
use super::{
    App, Arrived, Loaded, SAVE, SAVE_AS, SAVE_CLOSE, WM_APP_LOADED, WM_APP_SAVED, load, post,
};
use crate::file_dialog;
use crate::files::{self, FILES};
use crate::message::{self, CANCEL, NO, YES};

/// A tab whose file is written to now.
pub struct Work {
    progress: Arc<Progress>,
    total: u64,
    /// The tab goes when it is done.
    close: bool,
}

/// What a thread did with a file.
pub struct Finished {
    id: TabId,
    started: Instant,
    outcome: Outcome,
}

enum Outcome {
    Saved(PathBuf, Result<Saved, Failure>),
    Patched(Result<(Arc<dyn Source>, Moved), patch::Failure>),
    /// Something was written to this file.
    Exported(PathBuf, Result<(), String>),
}

/// What is known at the start of the program.
#[derive(Default)]
pub struct Before {
    /// Tabs that are not there yet.
    waiting: usize,
    /// Copies of originals that were there, and those that are needed.
    copies: Vec<PathBuf>,
    needed: Vec<PathBuf>,
    /// Journals that cannot be read.
    pub damaged: usize,
}

impl App {
    /// Tells the user something that needs no answer.
    pub(super) fn say(&self, text: &str) {
        message::tell(self.hwnd, APP_NAME, text);
    }

    fn name_of(tab: &Tab) -> Name {
        Name {
            key: tab.key,
            untitled: tab.untitled,
            path: tab.path.clone(),
        }
    }

    /// The changes of this tab are kept from now on.
    pub(super) fn keep(&self, id: TabId) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let name = self.tabs.borrow().get(id).map(Self::name_of);
        let editor = self.editors.borrow().get(&id).cloned();
        if let (Some(name), Some(editor)) = (name, editor) {
            let origin = editor.borrow().source().origin();
            if editor.borrow().dirty()
                && let Some(copy) = origin.and_then(|origin| origin.copy)
            {
                recorder.adopt(name.key, copy);
            }
            editor.borrow_mut().set_log(recorder.add(name));
        }
    }

    fn session(&self) -> Session {
        let (tabs, editors, looks) = (
            self.tabs.borrow(),
            self.editors.borrow(),
            self.looks.borrow(),
        );
        let entry = |tab: &Tab| Entry {
            key: tab.key,
            untitled: tab.untitled,
            path: tab.path.clone(),
            pinned: tab.pinned,
            look: match editors.get(&tab.id) {
                Some(editor) => Some(editor.borrow().look()),
                None => looks.get(&tab.id).cloned(),
            },
        };
        Session {
            active: tabs.active_index().unwrap_or(0),
            tabs: tabs.all().iter().map(entry).collect(),
        }
    }

    /// Writes down which tabs there are, if that changed.
    pub(super) fn note_session(&self) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let text = self.session().write();
        if *self.noted.borrow() != text {
            recorder.set_session(text.clone());
            self.noted.replace(text);
        }
    }

    // The start.

    /// Opens the tabs of the last time.
    pub(super) fn restore(&self) {
        let (Some(folder), Some(_)) = (&self.store, &self.recorder) else {
            return;
        };
        self.finish_patches(folder);
        let text = recovery::read_session(folder);
        let mut session = text.map(|text| Session::read(&text)).unwrap_or_default();
        let keys = recovery::keys(folder).unwrap_or_default();
        let mut damaged = 0;
        for key in &keys {
            if session.tabs.iter().any(|tab| tab.key == *key) {
                continue;
            }
            // The program ended before it could note this tab.
            match recovery::name(folder, *key) {
                Ok(name) => session.tabs.push(Entry {
                    key: *key,
                    untitled: name.untitled,
                    path: name.path,
                    pinned: false,
                    look: None,
                }),
                Err(_) if recovery::set_aside(folder, *key).is_ok() => damaged += 1,
                Err(_) => {}
            }
        }
        *self.before.borrow_mut() = Before {
            waiting: session.tabs.len(),
            copies: recovery::copies(folder),
            needed: Vec::new(),
            damaged,
        };
        for entry in &session.tabs {
            let id = self.tabs.borrow_mut().restore(entry);
            if let Some(look) = &entry.look {
                self.looks.borrow_mut().insert(id, look.clone());
            }
            self.asked.borrow_mut().push((id, Instant::now()));
            self.restoring.borrow_mut().insert(id);
            let (main, folder, entry) = (self.hwnd.0 as usize, folder.clone(), entry.clone());
            let (kept, limit) = (keys.contains(&entry.key), self.settings.borrow().copy_limit);
            let touched = self.touched.borrow().contains(&entry.key);
            let work = move || {
                let result = bring_back(&folder, &entry, kept, touched, limit);
                post(main, WM_APP_LOADED, Loaded { id, result });
            };
            if let Err(error) = thread::Builder::new().name("restore".into()).spawn(work) {
                let why = format!("No thread to read it: {error}");
                self.on_loaded(Loaded {
                    id,
                    result: Err(why),
                });
            }
        }
        self.tabs.borrow_mut().activate(session.active);
        if session.tabs.is_empty() {
            self.tidy();
        }
    }

    /// One more tab of the last time is there.
    pub(super) fn one_is_back(&self, needed: Option<PathBuf>) {
        let mut before = self.before.borrow_mut();
        before.needed.extend(needed);
        before.waiting = before.waiting.saturating_sub(1);
        if before.waiting == 0 {
            drop(before);
            self.tidy();
        }
    }

    /// Deletes copies that nothing needs. If a journal cannot be read, it is
    /// not known which these are.
    fn tidy(&self) {
        let before = std::mem::take(&mut *self.before.borrow_mut());
        if before.damaged > 0 {
            let folder = self.store.clone().unwrap_or_default();
            self.say(&format!(
                "Changes to {} files or tabs were kept, but cannot be read any more. The files \
                 with them are still in\n\n{}",
                before.damaged,
                folder.display()
            ));
            return;
        }
        let folder = self.store.as_ref();
        if folder.is_some_and(|folder| recovery::any_damaged(folder)) {
            return;
        }
        for copy in before.copies {
            if !before.needed.contains(&copy) {
                let _ = fs::remove_file(copy);
            }
        }
    }

    /// Sees to files that were being patched when the program ended.
    fn finish_patches(&self, folder: &Path) {
        for pending in patch::pending(folder) {
            let state = pending.state(FILES.identify);
            let state = match state {
                Patched::Partly => self.ask_patch(&pending),
                other => other,
            };
            match state {
                Patched::New => {
                    // The changes are in the file, so nothing is unsaved.
                    if recovery::discard(folder, pending.key).is_ok() {
                        pending.forget();
                    }
                }
                Patched::Old if recovery::name(folder, pending.key).is_err() => pending.forget(),
                Patched::Old => {
                    self.touched.borrow_mut().insert(pending.key);
                }
                Patched::Partly => {}
                Patched::Unknown(why) => self.say(&format!(
                    "{} was being changed when Oxied ended, and it cannot be repaired now: \
                     {why}.\n\nNothing was written to it. The old and the new bytes are kept.",
                    pending.path.display()
                )),
            }
        }
    }

    fn ask_patch(&self, pending: &Pending) -> Patched {
        let text = format!(
            "Oxied ended while it wrote changes into {} ({}). Some are in the file, others are \
             not.\n\nYes: write the rest of the changes\nNo: put the old bytes back\nCancel: \
             leave the file as it is and ask again at the next start",
            pending.path.display(),
            text::length(pending.bytes())
        );
        let answer = message::ask(self.hwnd, &text, &[YES, NO, ("Cancel", CANCEL)], 0);
        if answer == CANCEL {
            return Patched::Partly;
        }
        let new = answer == YES.1;
        match pending.finish(new, FILES.identify) {
            Ok(()) if new => Patched::New,
            Ok(()) => Patched::Old,
            Err(error) => Patched::Unknown(error.to_string()),
        }
    }

    /// The journals of files that got their old bytes back describe them as
    /// they were before. They are written anew, and then all is settled.
    pub(super) fn settle_patch(&self, id: TabId) {
        let key = self.tabs.borrow().get(id).map(|tab| tab.key);
        let (Some(key), Some(recorder), Some(folder)) = (key, &self.recorder, &self.store) else {
            return;
        };
        if !self.touched.borrow_mut().remove(&key) {
            return;
        }
        if let Some(editor) = self.editors.borrow().get(&id) {
            editor.borrow().doc().log_anew();
        }
        if recorder.flush().is_ok() {
            patch::forget(folder, key);
        }
    }

    /// Changes are there, but not the file they were made to.
    pub(super) fn conflict(
        &self,
        id: TabId,
        recovered: Arc<Recovered>,
        trouble: &Trouble,
    ) -> String {
        let count = recovered.pieces.parts(0..recovered.pieces.len());
        let count = count.iter().filter(|piece| piece.start >= ORIGINAL).count();
        self.conflicts.borrow_mut().insert(id, recovered);
        let places = if count == 1 { "place" } else { "places" };
        format!(
            "{trouble}. Your changes to it are kept: {count} {places}. Use File > Locate Original if the file is somewhere else now, or File > Export Changes to write them to a text \
             file. Closing this tab discards them"
        )
    }

    pub(super) fn locate(&self) {
        let Some(id) = self.active_id() else { return };
        let recovered = self.conflicts.borrow().get(&id).cloned();
        let (Some(recovered), Some(folder)) = (recovered, self.store.clone()) else {
            return;
        };
        let Some(path) = file_dialog::ask_files(self.hwnd).into_iter().next() else {
            return;
        };
        if self
            .tabs
            .borrow()
            .find(&path)
            .is_some_and(|other| other != id)
        {
            self.say("This file is open in another tab. Close that first.");
            return;
        }
        let limit = self.settings.borrow().copy_limit;
        // The user waits for this one; it reads some blocks only.
        let source = original(&folder, &recovered, Some(&path), false, limit);
        match source {
            Ok(source) => {
                self.conflicts.borrow_mut().remove(&id);
                self.tabs.borrow_mut().rename(id, path);
                let result = Ok(Arrived::Restored(source, recovered));
                self.on_loaded(Loaded { id, result });
                if let Some(editor) = self.editors.borrow().get(&id) {
                    editor.borrow().doc().log_anew();
                }
            }
            Err(trouble) => self.say(&format!(
                "{} cannot be used: {trouble}.\n\nThe changes are still kept.",
                path.display()
            )),
        }
    }

    // Saving.

    pub(super) fn active_id(&self) -> Option<TabId> {
        self.tabs.borrow().active().map(|tab| tab.id)
    }

    /// Whether the active tab has changes, and its file is being written now.
    pub(super) fn working(&self, id: TabId) -> bool {
        self.work.borrow().contains_key(&id)
    }

    /// The state of that, for the status bar.
    pub(super) fn progress(&self, id: TabId) -> Option<String> {
        let work = self.work.borrow();
        let work = work.get(&id)?;
        let done = u128::from(work.progress.done.load(Ordering::Relaxed));
        let percent = done * 100 / u128::from(work.total.max(1));
        Some(format!("Saving {} %", percent.min(100)))
    }

    /// Saves the active tab, and closes it after that if this is wanted.
    pub(super) fn save(&self, other_name: bool, close: bool) {
        let Some(id) = self.active_id() else { return };
        if self.working(id) {
            let progress = self.work.borrow().get(&id).map(|w| w.progress.clone());
            if let Some(progress) = progress
                && self.ask(&format!("{} is being saved. Stop that?", self.path()))
            {
                progress.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }
        let Some(editor) = self.editor() else { return };
        let (untitled, path, title) = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.get(id) else { return };
            (tab.untitled > 0, tab.path.clone(), tab.title())
        };
        let gone = self.noticed.borrow().get(&id) == Some(&OnDisk::Gone);
        if !other_name && !untitled && !editor.borrow().dirty() && !gone {
            editor.borrow_mut().tell("Nothing to save");
            self.refresh_status();
            return;
        }
        if self.settings.borrow().final_newline {
            // Does nothing where one is, or where none belongs.
            self.input(Input::EndLine);
            if editor.borrow().typing() {
                let command = match (other_name, close) {
                    (true, _) => SAVE_AS,
                    (_, true) => SAVE_CLOSE,
                    _ => SAVE,
                };
                self.later.borrow_mut().push(command);
                return;
            }
        }
        let target = if other_name || untitled {
            let start = if untitled {
                let start = PathBuf::from(&title);
                match start.extension() {
                    Some(_) => start,
                    None => start.with_added_extension("txt"),
                }
            } else {
                path.clone()
            };
            let Some(target) = file_dialog::ask_target(self.hwnd, "Save As", &start) else {
                return;
            };
            if self
                .tabs
                .borrow()
                .find(&target)
                .is_some_and(|other| other != id)
            {
                self.say("This file is open in another tab. Close that first.");
                return;
            }
            target
        } else {
            path.clone()
        };
        let mind = target == path;
        self.write(id, target, mind, false, close);
    }

    /// With `mind` the file must be as it was; with `part` it may lose its
    /// other names.
    fn write(&self, id: TabId, target: PathBuf, mind: bool, part: bool, close: bool) {
        let editor = self.editors.borrow().get(&id).cloned();
        let key = self.tabs.borrow().get(id).map(|tab| tab.key);
        let (Some(editor), Some(key)) = (editor, key) else {
            return;
        };
        let progress = Arc::new(Progress::default());
        let (job, total) = {
            let mut editor = editor.borrow_mut();
            let recorder = self.recorder.clone();
            let begun = recorder.clone().map(|recorder| -> save::Begun {
                Box::new(move |path: &Path| recorder.saving(key, path.to_path_buf()))
            });
            let note = recorder.map(|recorder| -> save::Note {
                Box::new(move |replacement| recorder.replacing(key, replacement))
            });
            let job = save::Job {
                snapshot: editor.snapshot(),
                number: editor.doc().number(),
                target: target.clone(),
                old: editor.start_saving(),
                expected: mind.then(|| editor.source()),
                part,
                files: FILES,
                progress: progress.clone(),
                begun,
                note,
            };
            (job, editor.len())
        };
        let work = Work {
            progress,
            total,
            close,
        };
        let (main, recorder) = (self.hwnd.0 as usize, self.recorder.clone());
        let started = Instant::now();
        let run = move || {
            // So that the journal has this revision by itself.
            if let Some(recorder) = recorder {
                let _ = recorder.flush();
            }
            let result = save::save(&job);
            drop(job);
            let outcome = Outcome::Saved(target, result);
            let finished = Finished {
                id,
                started,
                outcome,
            };
            post(main, WM_APP_SAVED, finished);
        };
        match thread::Builder::new().name("save".into()).spawn(run) {
            Ok(_) => drop(self.work.borrow_mut().insert(id, work)),
            Err(error) => {
                editor.borrow_mut().saving_failed(None);
                self.say(&format!("Not saved: {error}"));
            }
        }
        self.refresh_status();
    }

    pub(super) fn on_finished(&self, finished: Finished) {
        let id = finished.id;
        let ms = finished.started.elapsed().as_secs_f64() * 1000.0;
        metrics::log(format_args!("saved ms={ms:.1}"));
        let work = match finished.outcome {
            Outcome::Exported(path, result) => {
                match result {
                    Ok(()) => self.tell(&format!("Written to {}", path.display())),
                    Err(why) => self.say(&format!("{} was not written: {why}", path.display())),
                }
                return;
            }
            _ => self.work.borrow_mut().remove(&id),
        };
        let editor = self.editors.borrow().get(&id).cloned();
        let Some(editor) = editor else { return };
        let close = work.is_some_and(|work| work.close);
        match finished.outcome {
            Outcome::Saved(target, Ok(saved)) => {
                let name = {
                    let mut tabs = self.tabs.borrow_mut();
                    tabs.rename(id, target);
                    tabs.get(id).map(Self::name_of)
                };
                // The name first: the journal may be written anew.
                if let (Some(recorder), Some(name)) = (&self.recorder, name) {
                    recorder.rename(name);
                }
                let mut editor = editor.borrow_mut();
                editor.saved_as(saved.source, saved.moved, false);
                self.noticed.borrow_mut().remove(&id);
                let dirty = editor.dirty();
                drop(editor);
                if close && !dirty {
                    self.close(id);
                    return;
                }
            }
            Outcome::Saved(target, Err(failure)) => {
                editor.borrow_mut().saving_failed(None);
                self.on_changed();
                let name = target.display();
                match failure {
                    Failure::Changed => {
                        // This question is enough.
                        self.noticed.borrow_mut().insert(id, OnDisk::Changed);
                        if self.ask(&format!(
                            "Another program changed {name}.\n\nReplace it with what is in this \
                             tab? The other changes are lost then."
                        )) {
                            self.write(id, target, false, false, close);
                        }
                    }
                    Failure::Linked(count) => {
                        if self.ask(&format!(
                            "{name} is one of {count} names of the same file (hard links).\n\n\
                             Save it as a file of its own? The other names keep the old content."
                        )) {
                            self.write(id, target, true, true, close);
                        }
                    }
                    Failure::Cancelled => self.tell("Not saved"),
                    Failure::Failed(why) => self.say(&format!(
                        "{name} was not saved: {why}.\n\nYour changes are still in the tab. File \
                         > Save As can write them somewhere else."
                    )),
                }
            }
            Outcome::Patched(Ok((source, moved))) => {
                editor.borrow_mut().saved_as(source, moved, true);
                self.noticed.borrow_mut().remove(&id);
                let key = self.tabs.borrow().get(id).map(|tab| tab.key);
                if let (Some(recorder), Some(folder), Some(key)) =
                    (&self.recorder, &self.store, key)
                    && recorder.flush().is_ok()
                {
                    patch::forget(folder, key);
                }
            }
            Outcome::Patched(Err(failure)) => {
                editor.borrow_mut().saving_failed(failure.source);
                self.on_changed();
                self.say(&format!("The changes were not written: {}.", failure.why));
            }
            Outcome::Exported(..) => {}
        }
        self.on_changed();
        self.refresh_menu();
        self.close_goes_on();
    }

    /// The journal of this tab gets its new name.
    pub(super) fn renamed(&self, id: TabId) {
        let name = self.tabs.borrow().get(id).map(Self::name_of);
        if let (Some(recorder), Some(name)) = (&self.recorder, name) {
            recorder.rename(name);
        }
        if let Some(editor) = self.editors.borrow().get(&id) {
            editor.borrow().doc().log_anew();
        }
    }

    fn tell(&self, note: &str) {
        if let Some(editor) = self.editor() {
            editor.borrow_mut().tell(note);
        }
        self.refresh_status();
    }

    /// Writes changes that keep the length into the file itself.
    pub(super) fn patch(&self) {
        let (Some(id), Some(editor)) = (self.active_id(), self.editor()) else {
            return;
        };
        if self.working(id) {
            return;
        }
        let tab = self
            .tabs
            .borrow()
            .get(id)
            .map(|tab| (tab.key, tab.untitled));
        let (Some((key, 0)), Some(folder), Some(recorder), Some(private)) = (
            tab,
            self.store.clone(),
            self.recorder.clone(),
            files::private_folder(),
        ) else {
            return self.tell("This needs a file, and the session to be on");
        };
        let snapshot = editor.borrow().snapshot();
        let ranges = match patch::plan(&snapshot) {
            Ok(ranges) if ranges.is_empty() => return self.tell("Nothing to write"),
            Ok(ranges) => ranges,
            Err(why) => return self.tell(&why),
        };
        let bytes: u64 = ranges.iter().map(|range| range.end - range.start).sum();
        let first = ranges[0].start;
        if !self.ask(&format!(
            "Write {} at {} places directly into {}? The first is at offset {} (0x{first:X}).\n\n\
             This is quick, but the file is changed in place, not replaced by a complete new one. \
             The old bytes are kept until it is done, so that an interruption can be repaired.",
            text::length(bytes),
            ranges.len(),
            self.path(),
            text::group_digits(first)
        )) {
            return;
        }
        // Something may have been typed or read while it was asked.
        if editor.borrow().snapshot().pieces() != snapshot.pieces() {
            return self.tell("Not written: the content changed meanwhile");
        }
        editor.borrow_mut().start_patching();
        let job = patch::Job {
            snapshot,
            ranges,
            key,
            folder,
            private,
            limit: self.settings.borrow().copy_limit,
            identify: FILES.identify,
        };
        let (main, started) = (self.hwnd.0 as usize, Instant::now());
        let run = move || {
            // If the changes are safe, the patch can be repeated.
            let result = match recorder.flush() {
                Ok(()) => patch::patch(&job),
                Err(why) => Err(patch::Failure { why, source: None }),
            };
            drop(job);
            let outcome = Outcome::Patched(result);
            let finished = Finished {
                id,
                started,
                outcome,
            };
            post(main, WM_APP_SAVED, finished);
        };
        match thread::Builder::new().name("patch".into()).spawn(run) {
            Ok(_) => {
                let work = Work {
                    progress: Arc::default(),
                    total: bytes,
                    close: false,
                };
                self.work.borrow_mut().insert(id, work);
            }
            Err(error) => {
                editor.borrow_mut().saving_failed(None);
                self.say(&format!("Not written: {error}"));
            }
        }
        self.refresh_status();
    }

    /// Runs this on a thread and tells the user how it went.
    fn export(
        &self,
        target: PathBuf,
        work: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        let Some(id) = self.active_id() else { return };
        let (main, started) = (self.hwnd.0 as usize, Instant::now());
        let run = move || {
            let result = work(&target);
            let outcome = Outcome::Exported(target, result);
            let finished = Finished {
                id,
                started,
                outcome,
            };
            post(main, WM_APP_SAVED, finished);
        };
        if let Err(error) = thread::Builder::new().name("export".into()).spawn(run) {
            self.say(&format!("Not written: {error}"));
        }
    }

    pub(super) fn export_selection(&self) {
        let Some(editor) = self.editor() else { return };
        let (snapshot, range) = {
            let editor = editor.borrow();
            (editor.snapshot(), editor.selection())
        };
        if range.is_empty() {
            return;
        }
        let start = PathBuf::from(format!("{}.part", self.title()));
        let title = "Save Selection As";
        let Some(target) = file_dialog::ask_target(self.hwnd, title, &start) else {
            return;
        };
        if self.tabs.borrow().find(&target).is_some() {
            return self.say("This file is open in a tab. Choose another name.");
        }
        self.export(target, move |target| {
            let progress = Progress::default();
            let done = save::export(&snapshot, range, target, &FILES, &progress);
            done.map_err(|failure| match failure {
                Failure::Failed(why) => why,
                other => format!("{other:?}"),
            })
        });
    }

    pub(super) fn export_changes(&self) {
        let Some(id) = self.active_id() else { return };
        let conflict = self.conflicts.borrow().get(&id).cloned();
        let snapshot = self.editor().map(|editor| editor.borrow().snapshot());
        let start = PathBuf::from(format!("{}.changes.txt", self.title()));
        let title = "Export Changes";
        let Some(target) = file_dialog::ask_target(self.hwnd, title, &start) else {
            return;
        };
        if self.tabs.borrow().find(&target).is_some() {
            return self.say("This file is open in a tab. Choose another name.");
        }
        let path = PathBuf::from(self.path());
        self.export(target, move |target| {
            let write = || -> std::io::Result<()> {
                let mut out = BufWriter::new(File::create(target)?);
                if let Some(recovered) = conflict {
                    let len = recovered.base.as_ref().map_or(0, |base| base.evidence.len);
                    let pieces = recovered.pieces.parts(0..recovered.pieces.len());
                    let read = |at, buf: &mut [u8]| recovered.read_added(at, buf);
                    patch::describe(&mut out, &path, len, &pieces, &read, None)?;
                } else if let Some(snapshot) = snapshot {
                    let (base, source) = snapshot.base();
                    let len = source.map_or(0, |source| source.len());
                    // The file is at 0, and everything else behind it.
                    let pieces: Vec<Piece> = snapshot
                        .pieces()
                        .into_iter()
                        .map(|piece| Piece {
                            start: recovery::outward(piece.start, base),
                            len: piece.len,
                        })
                        .collect();
                    let read =
                        |at, buf: &mut [u8]| snapshot.read_store(recovery::back(at, base), buf);
                    let old = source.map(|source| &**source);
                    patch::describe(&mut out, &path, len, &pieces, &read, old)?;
                }
                out.into_inner()?.sync_all()
            };
            write().map_err(|error| error.to_string())
        });
    }

    // The end.

    /// Asks what to do with changes in the active tab, and closes it.
    pub(super) fn ask_close(&self) -> Closed {
        let Some(id) = self.active_id() else {
            return Closed::No;
        };
        if self.working(id) {
            self.tell("It is being saved. Ctrl+S can stop that");
            return Closed::No;
        }
        if self.conflicts.borrow().contains_key(&id) {
            if !self.ask(&format!(
                "The changes to {} are kept, but not saved. Discard them for good?",
                self.path()
            )) {
                return Closed::No;
            }
        } else if self.editor().is_some_and(|e| e.borrow().dirty()) {
            let text = format!("Save the changes to {}?", self.path());
            let answer = message::ask(self.hwnd, &text, &[YES, NO, ("Cancel", CANCEL)], 0);
            if answer == YES.1 {
                self.save(false, true);
                return match self.will_close(id) {
                    true => Closed::Later,
                    false => Closed::No,
                };
            }
            if answer == CANCEL {
                return Closed::No;
            }
        }
        self.close(id);
        Closed::Yes
    }

    pub(super) fn close(&self, id: TabId) {
        let closed = self.tabs.borrow_mut().close(id);
        let Some(tab) = closed else { return };
        self.asked.borrow_mut().retain(|(id, _)| *id != tab.id);
        self.editors.borrow_mut().remove(&id);
        self.noticed.borrow_mut().remove(&id);
        self.reloading.borrow_mut().remove(&id);
        self.looks.borrow_mut().remove(&id);
        self.conflicts.borrow_mut().remove(&id);
        self.stop_converting(id);
        if let Some(recorder) = &self.recorder {
            recorder.discard(tab.key);
        }
        self.note_session();
        self.refresh();
        self.close_goes_on();
    }

    /// Whether the program may end now. Everything is on the disk then.
    pub(super) fn ready_to_end(&self) -> bool {
        if !self.work.borrow().is_empty() {
            self.say("A file is still being saved. Wait for that, or stop it with Ctrl+S.");
            return false;
        }
        let Some(recorder) = &self.recorder else {
            return self.may_lose(true);
        };
        self.note_session();
        match recorder.flush() {
            Ok(()) => true,
            Err(why) => self.ask(&format!(
                "What is not saved could not be kept for the next start: {why}.\n\nExit and lose \
                 it? With No the tabs stay open, and File > Save As can write them somewhere \
                 else."
            )),
        }
    }

    /// The same for the end of Windows, which does not wait for answers.
    pub(super) fn can_end(&self) -> bool {
        if !self.work.borrow().is_empty() {
            return false;
        }
        match &self.recorder {
            Some(recorder) => {
                self.note_session();
                recorder.flush().is_ok()
            }
            None => !self.editors.borrow().values().any(|e| e.borrow().dirty()),
        }
    }

    /// Where the changes are kept, and how much that is.
    pub(super) fn about_recovery(&self) {
        let Some(folder) = files::session_folder() else {
            return;
        };
        let (count, size) = recovery::size(&folder).unwrap_or_default();
        let state = match self.recorder.as_ref().map(|recorder| recorder.problem()) {
            None => "This window has no session: changes that are not saved are lost when it \
                     closes or the computer stops."
                .to_string(),
            Some(None) => "Changes that are not saved are kept there and come back at the next \
                           start, also after a crash."
                .to_string(),
            Some(Some(why)) => format!("The last changes could not be written there: {why}"),
        };
        if self.ask(&format!(
            "{}\n\n{count} files or tabs with changes, {} altogether.\n\n{state} Closing a tab \
             without saving discards its changes.\n\nOpen the folder?",
            folder.display(),
            text::length(size)
        )) {
            // SAFETY: opens a folder of ours in Explorer; the strings outlive
            // the call.
            unsafe {
                let folder = HSTRING::from(folder.as_os_str());
                ShellExecuteW(
                    Some(self.hwnd),
                    w!("open"),
                    &folder,
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
        }
    }

    pub(super) fn save_settings(&self) {
        let Some(path) = files::settings_file() else {
            return;
        };
        let result = self.settings.borrow_mut().save(&path);
        if let Err(error) = result {
            self.say(&format!("{} was not written: {error}", path.display()));
        }
    }

    pub(super) fn toggle_session(&self) {
        let on = !self.settings.borrow().session;
        self.settings.borrow_mut().session = on;
        self.save_settings();
        self.say(if on {
            "From the next start on, Oxied opens the same tabs again and keeps changes that are \
             not saved."
        } else {
            "From the next start on, Oxied begins without tabs and asks before changes are lost. \
             Changes that are kept now stay where they are until you close their tabs."
        });
    }
}

pub fn start_recorder(
    store: recovery::Store,
    every: std::time::Duration,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> std::io::Result<Arc<Recorder>> {
    Recorder::start(store, every, wake).map(Arc::new)
}

fn original(
    folder: &Path,
    recovered: &Recovered,
    at: Option<&Path>,
    touched: bool,
    limit: u64,
) -> Result<Arc<dyn Source>, Trouble> {
    let private = files::private_folder().unwrap_or_else(|| folder.to_path_buf());
    let folders = Folders {
        private: &private,
        recovery: Some(folder),
        limit,
    };
    recovered.original(folder, at, touched, FILES.identify, &folders)
}

/// Reads a tab of the last time. Runs on a thread of its own.
fn bring_back(
    folder: &Path,
    entry: &Entry,
    kept: bool,
    touched: bool,
    limit: u64,
) -> Result<Arrived, String> {
    let plain = || {
        if entry.untitled > 0 {
            return Ok(Arrived::File(untitled()));
        }
        load(&entry.path)
            .map(Arrived::File)
            .map_err(|error| error.to_string())
    };
    if !kept {
        return plain();
    }
    let private = files::private_folder();
    let recovered = recovery::recover(folder, entry.key, private.as_deref());
    let Ok(mut recovered) = recovered else {
        recovery::set_aside(folder, entry.key).map_err(|error| error.to_string())?;
        return plain().map(|arrived| match arrived {
            Arrived::File(opened) => Arrived::Damaged(opened),
            other => other,
        });
    };
    let done = recovered.settle(FILES.identify);
    if let Some(leftover) = recovered.leftover.take()
        && leftover.extension().is_some_and(|e| e == "ox-new")
    {
        // A save that did not get as far as replacing the file. All of it is
        // in the journal.
        let _ = fs::remove_file(leftover);
    }
    if done {
        let path = recovered.name.path;
        let _ = recovery::discard(folder, entry.key);
        return load(&path)
            .map(|opened| Arrived::Saved(opened, path))
            .map_err(|error| error.to_string());
    }
    match original(folder, &recovered, None, touched, limit) {
        Ok(source) => Ok(Arrived::Restored(source, Arc::new(recovered))),
        Err(trouble) => Ok(Arrived::Conflict(Arc::new(recovered), trouble)),
    }
}

/// The content of a new tab.
pub fn untitled() -> Opened {
    Opened {
        source: Arc::new(Memory(Vec::new())),
        first: Arc::default(),
    }
}
