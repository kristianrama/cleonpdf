//! Where the reader was in every PDF, so a document always comes back at the very point it was
//! left: the point of the page at the window's top-left corner, the zoom, the page display and
//! the view rotation. It applies however the file is opened again (startup, Open, Open Recent, a
//! double-click, a reopened tab) and after a crash or a power cut.
//!
//! The places, and the list of open files ([`crate::last_session`]), are kept in one small file
//! beside the settings (`reading.json`), written about a second after something moved. It is not
//! part of the settings because eframe writes those every 30 seconds, over the old file: a power
//! cut in between loses the place, and one during the write loses the file. This one is replaced
//! whole ([`crate::editing::write_atomically`]), on a thread of its own so the flush to disk never
//! holds up scrolling. Local only, like the recent-files list, and cleared with it.
//!
//! A file is known by its path, and by its contents ([`FileMark`]) when it was moved or renamed.

use crate::canvas::{Fit, PageLayout, display_token, parse_display_token};

/// The reader's place in one document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadingPosition {
    /// The page counted as the current one (0-based).
    pub current: usize,
    /// The page `x` and `y` are measured on.
    pub page: usize,
    /// The point at the window's top-left corner, as fractions of the displayed page. Outside
    /// 0 to 1 when the corner is in the gutter or in the gap between pages.
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
    pub fit: Fit,
    pub layout: PageLayout,
    pub continuous: bool,
    pub cover: bool,
    /// Degrees clockwise: 0, 90, 180 or 270.
    pub rotation: u16,
}

/// How far outside a page the corner can be, in pages: a tiny page in a huge window.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const FAR: f32 = 1000.0;

// The web build has no files to come back to.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl ReadingPosition {
    pub(crate) fn to_json(self) -> serde_json::Value {
        let fit = match self.fit {
            Fit::Width => "width",
            Fit::Page => "page",
            Fit::Height => "height",
            Fit::None => "none",
        };
        serde_json::json!({
            "current": self.current,
            "page": self.page,
            "x": self.x,
            "y": self.y,
            "zoom": self.zoom,
            "fit": fit,
            "display": display_token(self.layout, self.continuous),
            "cover": self.cover,
            "rotation": self.rotation,
        })
    }

    /// Read what [`Self::to_json`] wrote. `None` when it makes no sense; the page is checked
    /// against the document when the place is applied, as the file may have changed since.
    pub(crate) fn from_json(v: &serde_json::Value) -> Option<Self> {
        let page = |key: &str| v[key].as_u64().and_then(|p| usize::try_from(p).ok());
        let number = |key: &str| v[key].as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        let (layout, continuous) = parse_display_token(v["display"].as_str()?)?;
        Some(Self {
            current: page("current")?,
            page: page("page")?,
            x: number("x")?.clamp(-FAR, FAR),
            y: number("y")?.clamp(-FAR, FAR),
            zoom: number("zoom")?.clamp(0.08, 64.0),
            fit: match v["fit"].as_str()? {
                "width" => Fit::Width,
                "page" => Fit::Page,
                "height" => Fit::Height,
                "none" => Fit::None,
                _ => return None,
            },
            layout,
            continuous,
            cover: v["cover"].as_bool().unwrap_or(false),
            rotation: match v["rotation"].as_u64() {
                Some(90) => 90,
                Some(180) => 180,
                Some(270) => 270,
                _ => 0,
            },
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use store::ReadingMemory;

#[cfg(not(target_arch = "wasm32"))]
mod store {
    use std::collections::HashMap;
    use std::fs::File;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Weak};
    use std::time::Duration;

    use cleonpdf_engine::DocId;

    use super::ReadingPosition;
    use crate::CleonPdfApp;
    use crate::last_session::{LastSession, absolute};

    /// How many files' places are kept, the most recently read first.
    const MAX_PLACES: usize = 500;
    /// Seconds between two writes while the reader keeps moving.
    const EVERY: f64 = 1.0;
    /// A start counts as sound once the app has run this many seconds.
    const SETTLED: f64 = 5.0;
    /// After this many starts in a row that did not last [`SETTLED`], the files stay closed once:
    /// one of them may be what stops the app.
    const MAX_UNFINISHED: u64 = 2;
    /// The file holds a few hundred short entries; anything much larger is not ours.
    const MAX_BYTES: u64 = 8 * 1024 * 1024;

    /// How long a start waits for the CleonPDF before it to let go of the places.
    const CLOSING: Duration = Duration::from_millis(500);
    /// How much of each end of a file its [`FileMark`] covers.
    const MARKED: usize = 64 * 1024;
    /// How many entries of a folder are looked at for a renamed file.
    const MAX_FOLDER: usize = 5000;

    /// What tells a file apart from others wherever it is: its length and a hash of its two ends
    /// (the end of a PDF changes with every save). A wrong match would only open a document at
    /// another one's place, so this doesn't need to stand up to an attacker.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct FileMark {
        len: u64,
        hash: u64,
    }

    impl FileMark {
        fn new(len: u64, head: &[u8], tail: &[u8]) -> Self {
            // FNV-1a: the same in every version of CleonPDF, unlike the standard library's hasher.
            let hash = head.iter().chain(tail).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
            Self { len, hash }
        }

        fn of(bytes: &[u8]) -> Self {
            let head = bytes.get(..MARKED).unwrap_or(bytes);
            let tail = bytes.get(bytes.len().saturating_sub(MARKED)..).unwrap_or(bytes);
            Self::new(bytes.len() as u64, head, tail)
        }

        /// Whether the file at `path` is this one, reading no more than its two ends.
        fn matches(self, path: &Path) -> bool {
            use std::io::{Read, Seek, SeekFrom};
            let read = || -> std::io::Result<bool> {
                // The length first: a folder of other files costs no reading.
                let meta = std::fs::metadata(path)?;
                if !meta.is_file() || meta.len() != self.len {
                    return Ok(false);
                }
                let mut f = File::open(path)?;
                let (mut head, mut tail) = (Vec::new(), Vec::new());
                f.by_ref().take(MARKED as u64).read_to_end(&mut head)?;
                f.seek(SeekFrom::Start(self.len.saturating_sub(MARKED as u64)))?;
                f.take(MARKED as u64).read_to_end(&mut tail)?;
                Ok(Self::new(self.len, &head, &tail) == self)
            };
            read().unwrap_or(false)
        }
    }

    /// What is remembered of one file.
    #[derive(Clone, Debug, PartialEq)]
    struct Place {
        /// Absolute.
        path: String,
        at: ReadingPosition,
        mark: Option<FileMark>,
        /// The file's number on its volume (macOS, where a file can be found by it).
        inode: Option<u64>,
    }

    impl Place {
        fn to_json(&self) -> serde_json::Value {
            let mut v = serde_json::json!({ "path": self.path, "at": self.at.to_json() });
            if let Some(m) = self.mark {
                v["len"] = m.len.into();
                v["hash"] = m.hash.into();
            }
            if let Some(n) = self.inode {
                v["inode"] = n.into();
            }
            v
        }

        fn from_json(v: &serde_json::Value) -> Option<Self> {
            Some(Self {
                path: v["path"].as_str()?.to_string(),
                at: ReadingPosition::from_json(&v["at"])?,
                mark: v["len"].as_u64().zip(v["hash"].as_u64()).map(|(len, hash)| FileMark { len, hash }),
                inode: v["inode"].as_u64(),
            })
        }

        /// Where the file is now that it is no longer at `path`: under another name in the same
        /// folder or, on macOS, anywhere on the same volume but the Trash.
        fn find_moved(&self) -> Option<String> {
            let mark = self.mark?;
            #[cfg(target_os = "macos")]
            if let Some(found) = self.inode.and_then(|inode| find_by_inode(Path::new(&self.path), inode))
                && mark.matches(&found)
            {
                return Some(found.to_string_lossy().into_owned());
            }
            let is_pdf = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            let entries = std::fs::read_dir(Path::new(&self.path).parent()?).ok()?;
            let found = entries.take(MAX_FOLDER).flatten().map(|e| e.path()).find(|p| is_pdf(p) && mark.matches(p))?;
            Some(found.to_string_lossy().into_owned())
        }
    }

    /// The path of file number `inode` on the volume `old` was on. macOS serves files by number
    /// under `/.vol/<device>/`; the device number changes between restarts, so it comes from the
    /// nearest folder of `old` that is still there.
    #[cfg(target_os = "macos")]
    fn find_by_inode(old: &Path, inode: u64) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::fs::MetadataExt;
        let device = old.ancestors().skip(1).find_map(|p| std::fs::metadata(p).ok())?.dev();
        let file = File::open(format!("/.vol/{device}/{inode}")).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_vec(rustix::fs::getpath(&file).ok()?.into_bytes()));
        let trashed = path.components().any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes");
        (!trashed).then_some(path)
    }

    #[cfg(target_os = "macos")]
    fn inode(path: &str) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| m.ino())
    }

    #[cfg(not(target_os = "macos"))]
    fn inode(_: &str) -> Option<u64> {
        None
    }

    /// What the file holds.
    #[derive(Debug, Default)]
    struct Saved {
        places: Vec<Place>,
        session: Option<LastSession>,
        /// Starts in a row that ended before the app had settled.
        unfinished: u64,
    }

    impl Saved {
        /// A missing, unreadable or malformed file is an empty one.
        fn load(file: &Path) -> Self {
            if std::fs::metadata(file).map_or(true, |m| m.len() > MAX_BYTES) {
                return Self::default();
            }
            let json = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
            let Some(v) = json else {
                log::warn!("the saved reading places can't be read; starting afresh");
                return Self::default();
            };
            let places = v["places"].as_array().map_or_else(Vec::new, |places| places.iter().filter_map(Place::from_json).take(MAX_PLACES).collect());
            let session = v["session"].is_object().then(|| LastSession::from_json(&v["session"]));
            Self { places, session, unfinished: v["unfinished_starts"].as_u64().unwrap_or(0) }
        }

        fn save(&self, file: &Path) -> std::io::Result<()> {
            let places: Vec<serde_json::Value> = self.places.iter().map(Place::to_json).collect();
            let v = serde_json::json!({ "places": places, "session": self.session, "unfinished_starts": self.unfinished });
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::editing::write_atomically(&file.to_string_lossy(), v.to_string().as_bytes())
        }
    }

    /// One update for the writer.
    #[derive(Default)]
    struct Update {
        /// Places of the files this window has shown; the file's other entries stay.
        places: Vec<Place>,
        /// The open files (`Some(None)`: keep no list), or `None` to leave the list alone.
        session: Option<Option<LastSession>>,
        unfinished: u64,
        /// Paths the user removed from the recent files.
        forgotten: Vec<String>,
        /// The user cleared the recent files: keep only `places`.
        forget_all: bool,
        /// Told once the update is on disk.
        done: Option<Sender<()>>,
    }

    /// Hold `file`'s lock, which tells the window whose open files are remembered from any
    /// further window. `None` when another CleonPDF holds it. Where locks don't work (some network
    /// folders) every window counts as the only one.
    fn lock(file: &Path) -> Option<Option<File>> {
        let path = file.with_extension("lock");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(f) = File::options().create(true).truncate(false).write(true).open(path) else { return Some(None) };
        match f.try_lock() {
            Ok(()) => Some(Some(f)),
            Err(std::fs::TryLockError::WouldBlock) => None,
            Err(std::fs::TryLockError::Error(_)) => Some(None),
        }
    }

    /// [`lock`], waiting a moment for a CleonPDF that is just closing: started again right after
    /// quitting, it must not take the one going away for another window and open nothing.
    fn lock_at_start(file: &Path) -> Option<Option<File>> {
        let end = std::time::Instant::now() + CLOSING;
        loop {
            let held = lock(file);
            if held.is_some() || std::time::Instant::now() >= end {
                return held;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Write updates until the app lets go of its end. The lock goes with the thread.
    fn write_updates(file: &Path, mut held: Option<Option<File>>, updates: &Receiver<Update>) {
        let mut failing = false;
        while let Ok(mut update) = updates.recv() {
            // Only the newest state counts, but nothing the user asked to forget may be missed.
            let mut done: Vec<Sender<()>> = update.done.take().into_iter().collect();
            while let Ok(mut newer) = updates.try_recv() {
                done.extend(newer.done.take());
                newer.forget_all |= update.forget_all;
                newer.forgotten.append(&mut update.forgotten);
                newer.session = newer.session.or(update.session);
                update = newer;
            }
            // The window that held the lock may have closed since.
            if held.is_none() {
                held = lock(file);
            }
            let mut saved = Saved::load(file);
            let kept = std::mem::take(&mut saved.places);
            saved.places = update.places;
            if !update.forget_all {
                let fresh: std::collections::HashSet<String> = saved.places.iter().map(|p| p.path.clone()).collect();
                saved.places.extend(kept.into_iter().filter(|p| !fresh.contains(&p.path) && !update.forgotten.contains(&p.path)));
            }
            saved.places.truncate(MAX_PLACES);
            if held.is_some() {
                saved.unfinished = update.unfinished;
                if let Some(session) = update.session {
                    saved.session = session;
                }
            }
            match saved.save(file) {
                Ok(()) => failing = false,
                // Once, not every second.
                Err(e) if !failing => {
                    failing = true;
                    log::warn!("couldn't save the reading places: {e}");
                }
                Err(_) => {}
            }
            for d in done {
                let _ = d.send(());
            }
        }
    }

    /// The mark of an open document, with what it was made from.
    struct Marked {
        /// The buffer the saved file begins, and the file's length.
        bytes: Weak<Vec<u8>>,
        len: usize,
        path: String,
        mark: FileMark,
        inode: Option<u64>,
    }

    /// The app's side: the places of the files shown since it started, and the way to the disk.
    #[derive(Default)]
    pub(crate) struct ReadingMemory {
        /// Most recently moved in first.
        places: Vec<Place>,
        /// The marks of the open documents, and which saved bytes each was made from.
        marks: HashMap<DocId, Marked>,
        /// `None` keeps places for this run only (tests, embedders).
        file: Option<PathBuf>,
        writer: Option<(Sender<Update>, std::thread::JoinHandle<()>)>,
        /// The state last handed to the writer, and when.
        written: Option<u64>,
        written_at: Option<f64>,
        started_at: Option<f64>,
        unfinished: u64,
        forgotten: Vec<String>,
        forget_all: bool,
        /// The user cleared the list: what the file held before no longer counts.
        cleared: bool,
    }

    impl ReadingMemory {
        fn record(&mut self, place: Place) {
            if let Some(i) = self.places.iter().position(|p| p.path == place.path) {
                if self.places.get(i) == Some(&place) {
                    return;
                }
                self.places.remove(i);
            }
            self.forgotten.retain(|p| *p != place.path);
            self.places.insert(0, place);
            self.places.truncate(MAX_PLACES);
        }

        /// Everything remembered now, this window's first. The file is read again each time:
        /// another window may have shown more since.
        fn all(&self) -> Vec<Place> {
            let mut all = self.places.clone();
            if !self.cleared
                && let Some(file) = &self.file
            {
                let saved = Saved::load(file).places;
                all.extend(saved.into_iter().filter(|s| !self.forgotten.contains(&s.path) && !self.places.iter().any(|p| p.path == s.path)));
            }
            all
        }

        /// The place in the file at `path` or, when that path is new, in the same file under the
        /// path it had before.
        fn find(&self, path: &str, mark: Option<FileMark>) -> Option<Place> {
            let mut all = self.all();
            let i = all.iter().position(|p| p.path == path).or_else(|| all.iter().position(|p| mark.is_some() && p.mark == mark))?;
            Some(all.swap_remove(i))
        }

        /// The mark and file number of open document `doc`, made again only after its file was
        /// saved or reloaded.
        fn mark(&mut self, doc: DocId, buffer: &Arc<Vec<u8>>, saved: &[u8], path: &str) -> (FileMark, Option<u64>) {
            if let Some(m) = self.marks.get(&doc).filter(|m| m.bytes.as_ptr() == Arc::as_ptr(buffer) && m.len == saved.len() && m.path == path) {
                return (m.mark, m.inode);
            }
            let (mark, inode) = (FileMark::of(saved), inode(path));
            self.marks.insert(doc, Marked { bytes: Arc::downgrade(buffer), len: saved.len(), path: path.to_string(), mark, inode });
            (mark, inode)
        }

        /// Document `doc` was closed.
        pub(crate) fn forget_mark(&mut self, doc: DocId) {
            self.marks.remove(&doc);
        }

        fn send(&mut self, session: Option<Option<LastSession>>, done: Option<Sender<()>>) {
            let Some((tx, _)) = &self.writer else { return };
            let update = Update {
                places: self.places.clone(),
                session,
                unfinished: self.unfinished,
                // Kept: a removed file's place must stay out until the file is shown again.
                forgotten: self.forgotten.clone(),
                forget_all: std::mem::take(&mut self.forget_all),
                done,
            };
            if tx.send(update).is_err() {
                log::warn!("the thread that saves the reading places is gone");
            }
        }

        /// [`Self::send`], and wait until it is on disk (not for ever: a dead network folder must
        /// not keep the app from closing).
        fn send_and_wait(&mut self, session: Option<Option<LastSession>>) {
            let (tx, rx) = channel();
            self.send(session, Some(tx));
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
    }

    impl CleonPdfApp {
        /// Keep the reader's place in every file, and the list of open files, in `file`. Call it
        /// after [`CleonPdfApp::restore`] and before [`CleonPdfApp::reopen_last_files`]: what
        /// `file` holds is newer than the settings. When another CleonPDF window is running, its
        /// files are not opened a second time here.
        pub fn enable_reading_memory(&mut self, file: PathBuf) {
            let held = lock_at_start(&file);
            let saved = Saved::load(&file);
            if held.is_none() {
                self.last_session = LastSession::default();
            } else if let Some(session) = saved.session {
                self.last_session = session;
            }
            self.reading.unfinished = saved.unfinished;
            let (tx, rx) = channel();
            let target = file.clone();
            self.reading.file = Some(file);
            match std::thread::Builder::new().name("reading-places".into()).spawn(move || write_updates(&target, held, &rx)) {
                Ok(handle) => self.reading.writer = Some((tx, handle)),
                Err(e) => log::warn!("reading places won't be saved: {e}"),
            }
        }

        /// Whether the last starts all died early, so the files must stay closed this time.
        /// Otherwise note, on disk before any file opens, that a start is under way.
        pub(crate) fn reopening_is_unsafe(&mut self) -> bool {
            if self.reading.writer.is_none() {
                return false;
            }
            if self.reading.unfinished >= MAX_UNFINISHED {
                self.reading.unfinished = 0;
                return true;
            }
            self.reading.unfinished = self.reading.unfinished.saturating_add(1);
            self.reading.send_and_wait(None);
            false
        }

        /// Take view `index` back to where the reader left `path`, if that is known.
        pub(crate) fn restore_place(&mut self, index: usize, path: &str) {
            let path = absolute(path);
            let mark = self.views.get(index).and_then(|v| self.session.get(v.id)).map(|d| FileMark::of(d.saved_bytes()));
            let Some(place) = self.reading.find(&path, mark) else { return };
            if let Some(view) = self.views.get_mut(index) {
                view.restore_position(place.at);
            }
            // Moved, not copied: the old path is of no more use.
            if place.path != path && !Path::new(&place.path).exists() {
                self.reading.places.retain(|p| p.path != place.path);
                self.reading.forgotten.push(place.path);
            }
        }

        /// Where the file that was at `path` is now, when it was moved or renamed.
        pub(crate) fn find_moved_file(&self, path: &str) -> Option<String> {
            self.reading.all().iter().find(|p| p.path == path)?.find_moved()
        }

        /// Note where view `index` is.
        pub(crate) fn record_place(&mut self, index: usize) {
            let Some(view) = self.views.get(index) else { return };
            let (Some(doc), Some(at)) = (self.session.get(view.id), view.reading_position()) else { return };
            let Some(path) = doc.path.as_deref().map(absolute) else { return };
            let (mark, inode) = self.reading.mark(view.id, doc.saved_buffer(), doc.saved_bytes(), &path);
            self.reading.record(Place { path, at, mark: Some(mark), inode });
        }

        fn record_places(&mut self) {
            // The active tab last: of two tabs on one file, the one in use counts.
            let active = self.active;
            for i in (0..self.views.len()).filter(|i| Some(*i) != active).chain(active) {
                self.record_place(i);
            }
        }

        /// The open files to remember; with the preference off, that there are none.
        fn session_for_disk(&self) -> Option<LastSession> {
            self.reopen_last_session.then(|| self.session_to_save())
        }

        /// After each frame: save what changed, at most once every [`EVERY`] seconds. A frame is
        /// asked for when a change has to wait, so the last one is never left behind.
        pub(crate) fn save_places(&mut self, ctx: &egui::Context) {
            if self.reading.writer.is_none() {
                return;
            }
            self.record_places();
            let now = ctx.input(|i| i.time);
            let started = *self.reading.started_at.get_or_insert(now);
            if self.reading.unfinished > 0 {
                if now - started >= SETTLED {
                    self.reading.unfinished = 0;
                } else {
                    ctx.request_repaint_after(Duration::from_secs_f64((SETTLED - (now - started)).clamp(0.01, SETTLED)));
                }
            }
            let session = self.session_for_disk();
            let mut hash = DefaultHasher::new();
            for Place { path, at, mark, .. } in &self.reading.places {
                mark.map(|m| m.hash).hash(&mut hash);
                (path, at.current, at.page, at.x.to_bits(), at.y.to_bits(), at.zoom.to_bits()).hash(&mut hash);
                (at.fit as u8, display_name(at), at.cover, at.rotation).hash(&mut hash);
            }
            (&session, self.reading.unfinished, &self.reading.forgotten, self.reading.forget_all).hash(&mut hash);
            let state = hash.finish();
            if self.reading.written == Some(state) {
                return;
            }
            let wait = self.reading.written_at.map_or(0.0, |at| EVERY - (now - at));
            if wait > 0.0 {
                ctx.request_repaint_after(Duration::from_secs_f64(wait.clamp(0.01, EVERY)));
                return;
            }
            self.reading.written = Some(state);
            self.reading.written_at = Some(now);
            self.reading.send(Some(session), None);
        }

        /// The app is closing: save now, wait for the disk, and let the next CleonPDF take over.
        pub fn finish_reading_memory(&mut self) {
            if self.reading.writer.is_none() {
                return;
            }
            self.record_places();
            self.reading.unfinished = 0;
            let session = self.session_for_disk();
            self.reading.send_and_wait(Some(session));
            if let Some((tx, handle)) = self.reading.writer.take() {
                drop(tx);
                // Not joined while a write hangs: closing must not hang with it.
                let end = std::time::Instant::now() + Duration::from_millis(500);
                while !handle.is_finished() && std::time::Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }

        /// The user cleared the recent files: forget every place but those of the open files.
        pub(crate) fn forget_places(&mut self) {
            self.reading.places.clear();
            self.reading.forgotten.clear();
            (self.reading.forget_all, self.reading.cleared) = (true, true);
            self.record_places();
        }

        /// The user removed `path` from the recent files.
        pub(crate) fn forget_place(&mut self, path: &str) {
            let path = absolute(path);
            self.reading.places.retain(|p| p.path != path);
            self.reading.forgotten.push(path);
            self.record_places();
        }
    }

    fn display_name(at: &ReadingPosition) -> &'static str {
        super::display_token(at.layout, at.continuous)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::canvas::{Fit, PageLayout};

        fn place(page: usize) -> ReadingPosition {
            ReadingPosition {
                current: page,
                page,
                x: -0.017_3,
                y: 0.437_219_6,
                zoom: 1.37,
                fit: Fit::None,
                layout: PageLayout::TwoUp,
                continuous: true,
                cover: true,
                rotation: 90,
            }
        }

        fn entry(path: &str, page: usize) -> Place {
            Place { path: path.into(), at: place(page), mark: Some(FileMark { len: u64::MAX, hash: u64::MAX - page as u64 }), inode: Some(7) }
        }

        fn found(app: &CleonPdfApp, path: &str) -> Option<ReadingPosition> {
            app.reading.find(path, None).map(|p| p.at)
        }

        struct Dir(PathBuf);
        impl Dir {
            fn new(name: &str) -> Self {
                let dir = std::env::temp_dir().join(format!("cleonpdf-reading-{name}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                Self(dir)
            }
            fn file(&self) -> PathBuf {
                self.0.join("reading.json")
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn a_place_survives_the_file_to_the_last_bit() {
            let dir = Dir::new("bits");
            let saved = Saved { places: vec![entry("/a.pdf", 41)], session: None, unfinished: 1 };
            saved.save(&dir.file()).unwrap();
            let back = Saved::load(&dir.file());
            assert_eq!((back.places, back.unfinished), (saved.places, 1));
        }

        #[test]
        fn damaged_files_and_entries_are_ignored() {
            let dir = Dir::new("damaged");
            std::fs::create_dir_all(&dir.0).unwrap();
            for bytes in [&b""[..], b"{", b"[]", b"\xff\xfe", br#"{"places":7,"session":[],"unfinished_starts":-1}"#] {
                std::fs::write(dir.file(), bytes).unwrap();
                let s = Saved::load(&dir.file());
                assert!(s.places.is_empty() && s.session.is_none() && s.unfinished == 0, "{bytes:?}");
            }
            let good = place(3).to_json();
            let with = |key: &str, value: serde_json::Value| {
                let mut v = good.clone();
                v[key] = value;
                ReadingPosition::from_json(&v)
            };
            assert_eq!(with("cover", true.into()), Some(place(3)));
            assert_eq!(with("page", (-1).into()), None);
            assert_eq!(with("x", serde_json::Value::Null), None);
            assert_eq!(with("fit", "sideways".into()), None);
            assert_eq!(with("y", 1e300.into()), None, "infinite once an f32");
            assert_eq!(with("zoom", 1e9.into()).map(|p| p.zoom), Some(64.0));
            assert_eq!(with("rotation", 45.into()).map(|p| p.rotation), Some(0));
        }

        #[test]
        fn two_windows_keep_each_others_places_and_the_first_ones_files() {
            let dir = Dir::new("windows");
            let files = |name: &str| LastSession { files: vec![crate::last_session::SessionFile { path: name.into(), page: 0 }], active: None };
            let mut first = CleonPdfApp::new();
            first.enable_reading_memory(dir.file());
            first.reading.record(entry("/a.pdf", 1));
            first.reading.send_and_wait(Some(Some(files("/a.pdf"))));
            let mut second = CleonPdfApp::new();
            second.last_session = files("/from-settings.pdf");
            second.enable_reading_memory(dir.file());
            assert_eq!(second.last_session, LastSession::default(), "the first window's files don't open twice");
            assert_eq!(found(&second, "/a.pdf"), Some(place(1)));
            second.reading.record(entry("/b.pdf", 2));
            second.reading.send_and_wait(Some(Some(files("/b.pdf"))));
            first.reading.record(entry("/a.pdf", 9));
            first.reading.send_and_wait(Some(Some(files("/a.pdf"))));
            let s = Saved::load(&dir.file());
            assert_eq!(s.places, [entry("/a.pdf", 9), entry("/b.pdf", 2)]);
            assert_eq!(s.session, Some(files("/a.pdf")));
            // The first window closes: from then on the second one's files are the session.
            first.finish_reading_memory();
            second.reading.send_and_wait(Some(Some(files("/b.pdf"))));
            assert_eq!(Saved::load(&dir.file()).session, Some(files("/b.pdf")));
        }

        /// Quit and start again at once: the old one may hold the lock a little longer.
        #[test]
        fn a_start_waits_for_the_cleonpdf_that_is_closing() {
            let dir = Dir::new("closing");
            let session = LastSession { files: vec![crate::last_session::SessionFile { path: "/a.pdf".into(), page: 0 }], active: None };
            Saved { session: Some(session.clone()), ..Default::default() }.save(&dir.file()).unwrap();
            let closing = lock(&dir.file()).unwrap();
            assert!(closing.is_some() && lock(&dir.file()).is_none());
            let ends = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                drop(closing);
            });
            let mut app = CleonPdfApp::new();
            app.enable_reading_memory(dir.file());
            ends.join().unwrap();
            assert_eq!(app.last_session, session);
        }

        #[test]
        fn clearing_the_recent_files_clears_the_places() {
            let dir = Dir::new("clear");
            // Windows adds the drive to these.
            let (a, b) = (absolute("/a.pdf"), absolute("/b.pdf"));
            Saved { places: vec![entry(&a, 1), entry(&b, 2)], ..Default::default() }.save(&dir.file()).unwrap();
            let mut app = CleonPdfApp::new();
            app.enable_reading_memory(dir.file());
            app.forget_place(&a);
            assert_eq!((found(&app, &a), found(&app, &b)), (None, Some(place(2))));
            app.reading.send_and_wait(None);
            assert_eq!(Saved::load(&dir.file()).places, [entry(&b, 2)]);
            app.forget_places();
            assert_eq!(found(&app, &b), None);
            app.reading.send_and_wait(None);
            assert!(Saved::load(&dir.file()).places.is_empty());
        }

        #[test]
        fn files_that_keep_killing_the_app_at_startup_stay_closed_once() {
            let dir = Dir::new("loop");
            let start = || {
                let mut app = CleonPdfApp::new();
                app.enable_reading_memory(dir.file());
                app
            };
            for _ in 0..2 {
                // Dropped without closing, like a crash.
                let mut app = start();
                assert!(!app.reopening_is_unsafe());
                if let Some((tx, handle)) = app.reading.writer.take() {
                    drop(tx);
                    handle.join().unwrap();
                }
            }
            let mut app = start();
            assert!(app.reopening_is_unsafe());
            app.finish_reading_memory();
            assert!(!start().reopening_is_unsafe(), "and are tried again the next time");
        }
    }
}
