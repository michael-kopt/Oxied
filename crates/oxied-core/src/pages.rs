//! Reads a source in pages, away from the thread that asks. What was read
//! stays in a cache that all files share, up to a limit.
//!
//! Nothing here waits: a page is there, or it is not there yet. The views
//! say which pages they need now, which replaces what they needed before, so
//! pages that were scrolled past are never read.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use crate::added::Added;
use crate::metrics;
use crate::pieces::{ADDED, ORIGINAL};
use crate::source::Source;

pub const PAGE: usize = 64 * 1024;
/// Pages from here on are of what was added, see [`crate::pieces`].
const ADDED_PAGE: u64 = ADDED / PAGE as u64;
/// How many pages every original has for itself.
const ORIGINAL_PAGES: u64 = ORIGINAL / PAGE as u64;
/// Of the cache, in bytes.
pub const DEFAULT_LIMIT: usize = 128 * 1024 * 1024;

/// Why bytes cannot be had now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Miss {
    /// This page has to be read first.
    Pending(u64),
    Failed(String),
}

/// Bytes by offset, as the views use them.
pub trait Bytes {
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Up to `count` bytes at `start`; fewer only at the end.
    fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, Miss>;

    /// Bytes are read in stretches, each of which is there or fails as one.
    /// The end of the one that has this offset.
    fn edge_after(&self, at: u64) -> u64 {
        ((at / PAGE as u64 + 1) * PAGE as u64).min(self.len())
    }

    /// And its start.
    fn edge_before(&self, at: u64) -> u64 {
        at / PAGE as u64 * PAGE as u64
    }
}

/// How the threads of the core reach the frontend.
#[derive(Clone)]
pub struct Host {
    /// Something is there that may have been waited for. Any thread.
    pub wake: Arc<dyn Fn() + Send + Sync>,
    /// Runs first on threads whose work is less urgent.
    pub background: fn(),
    /// Where files that only this program reads are put. Without it, no
    /// file is copied and all that is added stays in memory.
    pub private: Option<PathBuf>,
    /// Where copies of originals are put that are to be there after a crash.
    pub recovery: Option<PathBuf>,
    /// A file up to this length is copied before it is edited.
    pub copy_limit: u64,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Host")
    }
}

impl Host {
    /// For tests, and where nobody waits.
    pub fn silent() -> Self {
        Self {
            wake: Arc::new(|| {}),
            background: || {},
            private: None,
            recovery: None,
            copy_limit: crate::source::COPY_LIMIT,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing here leaves its data half changed when it panics.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The originals by number, with their lengths. One that nothing needs any
/// more is gone, but keeps its number.
pub type Originals = Arc<Vec<(u64, Option<Arc<dyn Source>>)>>;

type Key = (u64, u64);

#[derive(Default)]
struct Cached {
    /// By file and page: the bytes, and when they were used last.
    pages: HashMap<Key, (Arc<Vec<u8>>, u64)>,
    clock: u64,
    size: usize,
}

/// The pages of all open files.
pub struct Cache {
    limit: usize,
    cached: Mutex<Cached>,
    files: AtomicU64,
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cache").field("size", &self.size()).finish()
    }
}

impl Cache {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            limit,
            cached: Mutex::default(),
            files: AtomicU64::new(0),
        })
    }

    pub fn size(&self) -> usize {
        lock(&self.cached).size
    }

    fn get(&self, key: Key) -> Option<Arc<Vec<u8>>> {
        let mut cached = lock(&self.cached);
        cached.clock += 1;
        let now = cached.clock;
        let (page, used) = cached.pages.get_mut(&key)?;
        *used = now;
        Some(page.clone())
    }

    fn insert(&self, key: Key, page: Arc<Vec<u8>>) {
        let mut cached = lock(&self.cached);
        cached.clock += 1;
        let now = cached.clock;
        cached.size += page.len();
        if let Some((old, _)) = cached.pages.insert(key, (page, now)) {
            cached.size -= old.len();
        }
        // The new page stays, even if it alone is over the limit.
        while cached.size > self.limit && cached.pages.len() > 1 {
            let oldest = cached.pages.iter().min_by_key(|(_, (_, used))| *used);
            let Some(oldest) = oldest.map(|(key, _)| *key) else {
                break;
            };
            if let Some((old, _)) = cached.pages.remove(&oldest) {
                cached.size -= old.len();
            }
        }
    }

    fn forget(&self, file: u64) {
        let mut cached = lock(&self.cached);
        let mut freed = 0;
        cached.pages.retain(|(owner, _), (page, _)| {
            let keep = *owner != file;
            freed += if keep { 0 } else { page.len() };
            keep
        });
        cached.size -= freed;
    }
}

#[derive(Default)]
struct Queue {
    /// What each view needs, most urgent first.
    wanted: Vec<Vec<u64>>,
    failed: HashMap<u64, String>,
    /// Goes up when the bytes change; answers for an older one are dropped.
    revision: u64,
    closed: bool,
}

struct Shared {
    file: u64,
    originals: Mutex<Originals>,
    added: Arc<Added>,
    cache: Arc<Cache>,
    queue: Mutex<Queue>,
    work: Condvar,
}

/// The pages of one file and of what was added to it, read by a thread of
/// its own: a server that does not answer holds up nothing else.
pub struct Pager {
    shared: Arc<Shared>,
}

impl fmt::Debug for Pager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pager").field("len", &self.len()).finish()
    }
}

impl Pager {
    pub fn new(source: Arc<dyn Source>, cache: Arc<Cache>, host: Host) -> io::Result<Self> {
        let added = Arc::new(Added::new(host.private.clone()));
        Self::with_added(source, added, cache, host)
    }

    /// The same with something that was added before.
    pub fn with_added(
        source: Arc<dyn Source>,
        added: Arc<Added>,
        cache: Arc<Cache>,
        host: Host,
    ) -> io::Result<Self> {
        if source.len() >= ORIGINAL {
            return Err(io::Error::other("the file is too long"));
        }
        let shared = Arc::new(Shared {
            file: cache.files.fetch_add(1, Ordering::Relaxed),
            originals: Mutex::new(Arc::new(vec![(source.len(), Some(source))])),
            added,
            cache,
            queue: Mutex::default(),
            work: Condvar::new(),
        });
        let theirs = shared.clone();
        thread::Builder::new()
            .name("pages".into())
            .spawn(move || serve(&theirs, &host))?;
        Ok(Self { shared })
    }

    /// The original that the file is now.
    pub fn source(&self) -> Arc<dyn Source> {
        let originals = lock(&self.shared.originals);
        let last = originals
            .iter()
            .rev()
            .find_map(|(_, source)| source.clone());
        last.unwrap_or_else(|| Arc::new(crate::source::Memory(Vec::new())))
    }

    pub fn originals(&self) -> Originals {
        lock(&self.shared.originals).clone()
    }

    /// Where the store has the original that the file is now.
    pub fn base(&self) -> u64 {
        (lock(&self.shared.originals).len() as u64 - 1) * ORIGINAL
    }

    /// The file was saved, and is this one now. Returns where the store has
    /// it. `None` when there is no number left for it.
    pub fn add_source(&self, source: Arc<dyn Source>) -> Option<u64> {
        let mut originals = lock(&self.shared.originals);
        let start = originals.len() as u64 * ORIGINAL;
        if start >= ADDED {
            return None;
        }
        Arc::make_mut(&mut originals).push((source.len(), Some(source)));
        drop(originals);
        lock(&self.shared.queue).failed.clear();
        Some(start)
    }

    /// Closes the originals but the last, unless they are needed.
    pub fn keep_sources(&self, needed: impl Fn(u64) -> bool) {
        let mut originals = lock(&self.shared.originals);
        let last = originals.len() - 1;
        for (number, original) in Arc::make_mut(&mut originals).iter_mut().enumerate() {
            if number < last && !needed(number as u64) {
                original.1 = None;
            }
        }
    }

    pub fn added(&self) -> &Arc<Added> {
        &self.shared.added
    }

    /// Reads from somewhere else that has the same bytes.
    pub fn replace_source(&self, source: Arc<dyn Source>) {
        let mut originals = lock(&self.shared.originals);
        if let Some(last) = Arc::make_mut(&mut originals).last_mut() {
            *last = (source.len(), Some(source));
        }
        drop(originals);
        lock(&self.shared.queue).failed.clear();
    }

    /// Takes over a page that was read already.
    pub fn put(&self, page: u64, bytes: Vec<u8>) {
        if bytes.len() == self.page_len(page) {
            let key = (self.shared.file, page);
            self.shared.cache.insert(key, Arc::new(bytes));
        }
    }

    fn page_len(&self, page: u64) -> usize {
        page_len(&lock(&self.shared.originals), page)
    }

    fn page(&self, page: u64) -> Result<Arc<Vec<u8>>, Miss> {
        if let Some(bytes) = self.shared.cache.get((self.shared.file, page)) {
            return Ok(bytes);
        }
        match lock(&self.shared.queue).failed.get(&page) {
            Some(reason) => Err(Miss::Failed(reason.clone())),
            None => Err(Miss::Pending(page)),
        }
    }

    pub fn has(&self, page: u64) -> bool {
        !matches!(self.page(page), Err(Miss::Pending(_)))
    }

    /// The pages that a view needs from now on, in this order. Those it asked
    /// for before and does not name again are not read any more. The first
    /// view goes before the second.
    pub fn want(&self, view: usize, pages: Vec<u64>) {
        let pages: Vec<u64> = pages.into_iter().filter(|&page| !self.has(page)).collect();
        let mut queue = lock(&self.shared.queue);
        if queue.wanted.len() <= view {
            queue.wanted.resize(view + 1, Vec::new());
        }
        if queue.wanted[view] != pages {
            queue.wanted[view] = pages;
            self.shared.work.notify_one();
        }
    }

    /// The bytes are no longer what they were.
    pub fn invalidate(&self) {
        let mut queue = lock(&self.shared.queue);
        queue.revision += 1;
        queue.failed.clear();
        self.shared.cache.forget(self.shared.file);
    }
}

impl Bytes for Pager {
    fn len(&self) -> u64 {
        lock(&self.shared.originals)[0].0
    }

    fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, Miss> {
        let limit = if start < ADDED {
            let number = start / ORIGINAL;
            let originals = lock(&self.shared.originals);
            let len = originals.get(number as usize).map_or(0, |(len, _)| *len);
            number * ORIGINAL + len
        } else {
            u64::MAX
        };
        let end = start.saturating_add(count as u64).min(limit);
        let mut out = Vec::with_capacity(end.saturating_sub(start) as usize);
        let mut at = start;
        while at < end {
            let page = self.page(at / PAGE as u64)?;
            let from = (at % PAGE as u64) as usize;
            let to = page.len().min(from + (end - at) as usize);
            out.extend_from_slice(&page[from..to]);
            at += (to - from) as u64;
        }
        Ok(out)
    }
}

impl Drop for Pager {
    fn drop(&mut self) {
        lock(&self.shared.queue).closed = true;
        self.shared.work.notify_one();
        self.shared.cache.forget(self.shared.file);
    }
}

fn page_len(originals: &Originals, page: u64) -> usize {
    // Of what was added, only whole pages are read this way.
    if page >= ADDED_PAGE {
        return PAGE;
    }
    let number = (page / ORIGINAL_PAGES) as usize;
    let len = originals.get(number).map_or(0, |(len, _)| *len);
    let left = len.saturating_sub(page % ORIGINAL_PAGES * PAGE as u64);
    left.min(PAGE as u64) as usize
}

fn read_page(shared: &Shared, page: u64) -> Result<Vec<u8>, String> {
    let originals = lock(&shared.originals).clone();
    let mut bytes = vec![0; page_len(&originals, page)];
    let read = if page >= ADDED_PAGE {
        let start = (page - ADDED_PAGE) * PAGE as u64;
        shared.added.read_at(start, &mut bytes)
    } else {
        match originals.get((page / ORIGINAL_PAGES) as usize) {
            Some((_, Some(source))) => {
                source.read_at(page % ORIGINAL_PAGES * PAGE as u64, &mut bytes)
            }
            _ => Err(io::Error::other("the old file is closed")),
        }
    };
    match read {
        Ok(n) if n == bytes.len() => Ok(bytes),
        // Never pass zeros off as content.
        Ok(_) => Err("the file is shorter than it was".into()),
        Err(error) => Err(error.to_string()),
    }
}

fn serve(shared: &Shared, host: &Host) {
    loop {
        let (page, revision) = {
            let mut queue = lock(&shared.queue);
            loop {
                if queue.closed {
                    return;
                }
                let next = queue.wanted.iter_mut().find(|pages| !pages.is_empty());
                if let Some(pages) = next {
                    break (pages.remove(0), queue.revision);
                }
                queue = shared
                    .work
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        if shared.cache.get((shared.file, page)).is_some() {
            continue;
        }
        let started = Instant::now();
        let result = read_page(shared, page);
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let size = shared.cache.size();
            metrics::log(format_args!("read page={page} ms={ms:.2} cache={size}"));
        }
        {
            let mut queue = lock(&shared.queue);
            if queue.closed {
                return;
            }
            if queue.revision != revision {
                continue;
            }
            match result {
                Ok(bytes) => shared.cache.insert((shared.file, page), Arc::new(bytes)),
                Err(reason) => {
                    queue.failed.insert(page, reason);
                }
            }
        }
        (host.wake)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Says which page is read, and waits for permission.
    struct Slow {
        len: u64,
        asked: Mutex<mpsc::Sender<u64>>,
        go: Mutex<mpsc::Receiver<io::Result<usize>>>,
    }

    impl Source for Slow {
        fn len(&self) -> u64 {
            self.len
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
            let page = offset / PAGE as u64;
            lock(&self.asked).send(page).unwrap();
            buf.fill(page as u8);
            let n = lock(&self.go).recv().unwrap()?;
            Ok(n.min(buf.len()))
        }
    }

    struct Rig {
        pager: Pager,
        asked: mpsc::Receiver<u64>,
        go: mpsc::Sender<io::Result<usize>>,
        woken: mpsc::Receiver<()>,
    }

    const SOON: Duration = Duration::from_secs(10);

    fn rig(pages: u64, cache: Arc<Cache>) -> Rig {
        let (asked_to, asked) = mpsc::channel();
        let (go, go_from) = mpsc::channel();
        let (wake, woken) = mpsc::channel();
        let source = Slow {
            len: pages * PAGE as u64,
            asked: Mutex::new(asked_to),
            go: Mutex::new(go_from),
        };
        let wake = Mutex::new(wake);
        let host = Host {
            wake: Arc::new(move || {
                let _ = lock(&wake).send(());
            }),
            ..Host::silent()
        };
        Rig {
            pager: Pager::new(Arc::new(source), cache, host).unwrap(),
            asked,
            go,
            woken,
        }
    }

    #[test]
    fn a_page_is_pending_until_it_was_read() {
        let rig = rig(3, Cache::new(DEFAULT_LIMIT));
        let edge = PAGE as u64 - 1;
        assert_eq!(rig.pager.read(edge, 2), Err(Miss::Pending(0)));
        rig.pager.want(0, vec![0, 1]);
        for page in 0..2 {
            assert_eq!(rig.asked.recv_timeout(SOON), Ok(page));
            rig.go.send(Ok(PAGE)).unwrap();
            rig.woken.recv_timeout(SOON).unwrap();
        }
        assert_eq!(rig.pager.read(edge, 2), Ok(vec![0, 1]));
    }

    #[test]
    fn pages_scrolled_past_are_never_read() {
        let rig = rig(100, Cache::new(DEFAULT_LIMIT));
        rig.pager.want(0, vec![1, 2, 3]);
        assert_eq!(rig.asked.recv_timeout(SOON), Ok(1));
        rig.pager.want(0, vec![50]);
        rig.go.send(Ok(PAGE)).unwrap();
        assert_eq!(rig.asked.recv_timeout(SOON), Ok(50));
        rig.go.send(Ok(PAGE)).unwrap();
        rig.woken.recv_timeout(SOON).unwrap();
        rig.woken.recv_timeout(SOON).unwrap();
        assert!(rig.asked.try_recv().is_err());
    }

    #[test]
    fn an_answer_for_an_old_revision_is_dropped() {
        let rig = rig(2, Cache::new(DEFAULT_LIMIT));
        rig.pager.want(0, vec![0]);
        rig.asked.recv_timeout(SOON).unwrap();
        rig.pager.invalidate();
        rig.go.send(Ok(PAGE)).unwrap();
        rig.pager.want(0, vec![1]);
        rig.asked.recv_timeout(SOON).unwrap();
        rig.go.send(Ok(PAGE)).unwrap();
        rig.woken.recv_timeout(SOON).unwrap();
        assert!(!rig.pager.has(0) && rig.pager.has(1));
    }

    #[test]
    fn errors_and_short_reads_are_failures() {
        let rig = rig(2, Cache::new(DEFAULT_LIMIT));
        rig.pager.want(0, vec![0, 1]);
        rig.go.send(Err(io::Error::other("broken"))).unwrap();
        rig.go.send(Ok(10)).unwrap();
        rig.woken.recv_timeout(SOON).unwrap();
        rig.woken.recv_timeout(SOON).unwrap();
        assert_eq!(rig.pager.read(0, 1), Err(Miss::Failed("broken".into())));
        let short = "the file is shorter than it was".to_string();
        assert_eq!(rig.pager.read(PAGE as u64, 1), Err(Miss::Failed(short)));
    }

    #[test]
    fn the_cache_keeps_to_its_limit_and_drops_the_oldest() {
        let cache = Cache::new(3 * PAGE);
        let first = rig(9, cache.clone());
        for page in 0..3 {
            first.pager.put(page, vec![0; PAGE]);
        }
        assert!(first.pager.has(0)); // used again, so 1 is the oldest
        first.pager.put(3, vec![0; PAGE]);
        assert_eq!(cache.size(), 3 * PAGE);
        assert!(first.pager.has(0) && !first.pager.has(1) && first.pager.has(3));
        let second = rig(9, cache.clone());
        second.pager.put(0, vec![0; PAGE]);
        drop(first);
        assert_eq!(cache.size(), PAGE);
    }
}
