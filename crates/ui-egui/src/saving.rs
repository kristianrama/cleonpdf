//! Saving a document to its file: only what changed where the disk can do that, and on a thread
//! of its own when the file is large.
//!
//! **Only what changed.** An incremental save is the file as it was with the edits after it. APFS
//! (macOS), Btrfs and XFS (Linux) can clone a file in no time, sharing its blocks: the save clones
//! the file beside itself, adds the edits, and puts the clone in its place. It is as safe as
//! writing all of it (a power cut leaves the old file or the new one) and takes as long as the
//! edits do. Anywhere else, and whenever the file on disk may not be the one that was opened, all
//! of it is written.
//!
//! **On its own thread.** The document can be read while a large file is written. A change to it
//! waits for the save ([`cleonpdf_engine::Session::start_save`]), and so do closing it and quitting.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cleonpdf_engine::{DocId, SaveError, Saved};
use cleonpdf_platform::staging::{StagingName, create_staging, staging_suffixes};

use crate::CleonPdfApp;
use crate::editing::replace_file;
use crate::file_watch::Stamp;

/// Files at least this large are saved on a thread of their own. Smaller ones are written before
/// anyone could notice.
pub(crate) const BACKGROUND_FROM: usize = 16 * 1024 * 1024;
/// The bytes written between two updates of the progress bar.
const CHUNK: usize = 4 * 1024 * 1024;
/// How much of each end of the file on disk is compared before adding to a clone of it.
const COMPARED: usize = 64 * 1024;
/// Seconds before a save shows its progress, so a quick one doesn't flash a card.
const QUIET: f32 = 0.4;

/// What runs once a document is saved.
pub(crate) type AfterSave = Box<dyn FnOnce(&mut CleonPdfApp) + Send>;

/// A save being written on its own thread.
pub(crate) struct Saving {
    doc: DocId,
    dest: String,
    name: String,
    after: AfterSave,
    /// The version of the file it left on disk.
    stamp: Arc<Mutex<Option<Stamp>>>,
    written: Arc<AtomicU64>,
    total: usize,
    started: std::time::Instant,
}

/// How [`write_saved`] wrote the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    /// The edits were added to a clone of the file.
    Appended,
    /// All of it was written.
    Whole,
}

/// Put `bytes` in the file `dest`, all or nothing. `known` is the version of `dest` that the
/// document was read from or last saved as, and how many of `bytes` it holds: the rest is added to
/// a clone of it, when that can be done. `written` counts the bytes written.
fn write_saved(dest: &str, bytes: &[u8], known: Option<(Stamp, usize)>, written: &AtomicU64) -> std::io::Result<How> {
    if let Some((stamp, len)) = known
        && add_to_clone(Path::new(dest), bytes, stamp, len).unwrap_or(false)
    {
        return Ok(How::Appended);
    }
    replace_file(
        dest,
        |dir, name| create_staging(dir, name, StagingName::TagThenSuffix, staging_suffixes()),
        |f| {
            for chunk in bytes.chunks(CHUNK) {
                f.write_all(chunk)?;
                written.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            Ok(())
        },
        std::fs::File::sync_all,
    )?;
    Ok(How::Whole)
}

/// Replace `dest` by a clone of itself with the rest of `bytes` after it. `Ok(false)` or an error:
/// it can't be done, and nothing has changed.
fn add_to_clone(dest: &Path, bytes: &[u8], stamp: Stamp, len: usize) -> std::io::Result<bool> {
    let (Some(old), Some(new)) = (bytes.get(..len), bytes.get(len..)) else { return Ok(false) };
    let same_version = || Stamp::at(&dest.to_string_lossy()) == Some(stamp);
    if stamp.size() != len as u64 || !same_version() {
        return Ok(false);
    }
    let mut source = std::fs::File::open(dest)?;
    // The version says so already; its two ends must agree, in case times on this disk are coarse.
    let mut end = vec![0; len.min(COMPARED)];
    source.read_exact(&mut end)?;
    if !old.starts_with(&end) {
        return Ok(false);
    }
    source.seek(SeekFrom::Start((len - end.len()) as u64))?;
    source.read_exact(&mut end)?;
    if !old.ends_with(&end) {
        return Ok(false);
    }
    replace_file(
        &dest.to_string_lossy(),
        |dir, name| clone_beside(&source, dir, name),
        |f| {
            if f.seek(SeekFrom::End(0))? != len as u64 || !same_version() {
                return Err(std::io::Error::other("the file changed while it was being saved"));
            }
            f.write_all(new)
        },
        std::fs::File::sync_all,
    )?;
    Ok(true)
}

/// A clone of `source` under a staging name in `dir`, open for writing. Fails where the disk can't
/// clone, or `dir` is on another one.
#[cfg(target_os = "linux")]
fn clone_beside(source: &std::fs::File, dir: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let (path, file) = create_staging(dir, name, StagingName::TagThenSuffix, staging_suffixes())?;
    match rustix::fs::ioctl_ficlone(&file, source) {
        Ok(()) => Ok((path, file)),
        Err(e) => {
            drop(file);
            let _ = std::fs::remove_file(&path);
            Err(e.into())
        }
    }
}

#[cfg(target_os = "macos")]
fn clone_beside(source: &std::fs::File, dir: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    // `clonefile` makes the file itself, and refuses a name that is taken: free one it can use.
    let (path, file) = create_staging(dir, name, StagingName::TagThenSuffix, staging_suffixes())?;
    drop(file);
    std::fs::remove_file(&path)?;
    rustix::fs::fclonefileat(source, rustix::fs::CWD, &path, rustix::fs::CloneFlags::empty())?;
    // A clone of a read-only file is read-only: it is written whole, as before.
    std::fs::OpenOptions::new().write(true).open(&path).map(|file| (path.clone(), file)).inspect_err(|_| {
        let _ = std::fs::remove_file(&path);
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn clone_beside(_: &std::fs::File, _: &Path, _: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    Err(std::io::ErrorKind::Unsupported.into())
}

impl CleonPdfApp {
    /// Write document `id` to `dest`, make that the document's file, then run `after`. Returns
    /// `true` when that is done, `false` when it failed or goes on in the background.
    pub(crate) fn save_doc_to(&mut self, id: DocId, dest: &str, after: AfterSave) -> bool {
        // Save As answers on a later frame: commit what was typed meanwhile, too (#166), even
        // if another tab is active by then.
        if !self.commit_typing_in(id) || !self.flatten_fill_sign_for_save(id) {
            return false;
        }
        self.session.finish_save(id);
        let Some(doc) = self.session.get(id) else {
            self.notify_tr("The document was closed before it could be saved.");
            return false;
        };
        let (name, total) = (doc.name.clone(), doc.bytes.len());
        let stamp = Arc::new(Mutex::new(None));
        let written = Arc::new(AtomicU64::new(0));
        let write = {
            // The file on disk, as the document knows it.
            let known = (doc.path.as_deref() == Some(dest) && self.session.appends(id))
                .then(|| self.watch.known(id))
                .flatten()
                .map(|stamp| (stamp, doc.saved_bytes().len()));
            let (dest, stamp, written) = (dest.to_string(), stamp.clone(), written.clone());
            move |bytes: &[u8]| {
                write_saved(&dest, bytes, known, &written)?;
                // At once: a program that changes the file from now on makes another version.
                *stamp.lock().unwrap_or_else(PoisonError::into_inner) = Stamp::at(&dest);
                Ok(())
            }
        };
        if total >= self.background_save_from
            && !self.run_inline
            && let Some(ctx) = self.ctx.clone()
            && self.session.start_save(id, dest.to_string(), write.clone(), move || ctx.request_repaint())
        {
            let dest = dest.to_string();
            self.saving.push(Saving { doc: id, dest, name, after, stamp, written, total, started: std::time::Instant::now() });
            return false;
        }
        let outcome = self.session.save(id, false, Some(dest.to_string()), write);
        let stamp = *stamp.lock().unwrap_or_else(PoisonError::into_inner);
        let saved = self.save_ended(id, dest, &name, stamp, outcome);
        if saved {
            after(self);
        }
        saved
    }

    /// Say how a save ended and bring the tab up to date. Returns whether it was saved.
    fn save_ended(&mut self, id: DocId, dest: &str, name: &str, stamp: Option<Stamp>, outcome: Result<Saved, SaveError<std::io::Error>>) -> bool {
        if !matches!(outcome, Err(SaveError::NotMade(_) | SaveError::NotWritten(_))) {
            // Our own write is not a change on disk to reload (#431).
            self.watch.known_as(id, stamp);
        }
        if let Some(doc) = self.session.get(id)
            && let Some(view) = self.views.iter_mut().find(|v| v.id == id)
        {
            // Saved as it was shown, the document has nothing to draw again: the reader scrolls on.
            if outcome.as_ref().map_or(true, |s| s.redraw) {
                view.document_changed(&doc.info);
            }
            if outcome.is_ok() {
                // Saving over a version that changed on disk keeps this one: nothing to ask.
                view.disk_changed = false;
            }
        }
        let e = match outcome {
            Ok(_) => {
                if self.session.get(id).is_none_or(|d| !d.dirty) {
                    self.forget_recovery(id);
                }
                self.notify_fmt("Saved {name}", &[("name", &crate::editing::short_name(dest))]);
                return true;
            }
            Err(SaveError::NotReopened(e)) => {
                self.notify_fmt("Saved, but reopening failed: {e}", &[("e", &e.to_string())]);
                return false;
            }
            Err(SaveError::NotMade(e)) => (name, e.to_string()),
            Err(SaveError::NotWritten(e)) => (dest, e.to_string()),
        };
        self.notify_fmt("Couldn't save {name}: {e}", &[("name", e.0), ("e", &e.1)]);
        false
    }

    /// Every frame: finish the saves that have ended, and show how the others are doing.
    pub(crate) fn poll_saves(&mut self) {
        for (id, outcome) in self.session.finished_saves() {
            let Some(i) = self.saving.iter().position(|s| s.doc == id) else { continue };
            let s = self.saving.remove(i);
            let stamp = *s.stamp.lock().unwrap_or_else(PoisonError::into_inner);
            if self.save_ended(id, &s.dest, &s.name, stamp, outcome) {
                (s.after)(self);
            }
        }
        // The card belongs to an optimization while one runs.
        if self.optimize_run.is_some() {
            self.save_card = false;
        } else if let Some(s) = self.saving.first().filter(|s| s.started.elapsed().as_secs_f32() >= QUIET) {
            let fraction = s.written.load(Ordering::Relaxed) as f32 / s.total.max(1) as f32;
            let label = crate::i18n::fmt(tl!("Saving {name}…"), &[("name", &crate::editing::short_name(&s.dest))]);
            self.progress_notice = Some(crate::widgets::ProgressNotice { label, fraction, cancellable: false });
            self.save_card = true;
        } else if std::mem::take(&mut self.save_card) {
            self.progress_notice = None;
        }
        if !self.saving.is_empty()
            && let Some(ctx) = &self.ctx
        {
            // For the card to appear.
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Wait for the saves being written: the user closes a document or quits.
    pub(crate) fn wait_for_saves(&mut self) {
        // Finishing one can start another (closing asks to save the next document).
        while let Some(id) = self.saving.first().map(|s| s.doc) {
            self.session.finish_save(id);
            let before = self.saving.len();
            self.poll_saves();
            if self.saving.len() >= before && self.saving.first().is_some_and(|s| s.doc == id) && !self.session.is_saving(id) {
                // Never seen: its outcome is gone, so don't wait for it for ever.
                self.saving.remove(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;

    use super::*;
    use crate::{CloseRequest, SaveTarget};

    /// An `n`-page document.
    fn fixture(n: usize) -> Vec<u8> {
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
        let mut objs = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 200 300] >>", kids.join(" ")),
        ];
        objs.extend((0..n).map(|_| "<< /Type /Page /Parent 2 0 R >>".to_string()));
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
        for (i, o) in objs.iter().enumerate() {
            xref += &format!("{:010} 00000 n \n", out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let at = out.len();
        out.extend_from_slice(format!("{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n", objs.len() + 1).as_bytes());
        out
    }

    struct Dir(PathBuf);
    impl Dir {
        /// `CLEONPDF_TEST_CLONES` names a folder on a disk that can clone files, for Linux, where the
        /// temporary folder seldom is on one.
        fn new(test: &str) -> Self {
            let root = std::env::var_os("CLEONPDF_TEST_CLONES").map_or_else(std::env::temp_dir, PathBuf::from);
            let dir = root.join(format!("cleonpdf-saving-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn file(&self, name: &str, bytes: &[u8]) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        }
        fn names(&self) -> Vec<String> {
            std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Where the disk is known to clone files: CI's Mac, and any folder given for it.
    fn clones() -> bool {
        cfg!(target_os = "macos") || std::env::var_os("CLEONPDF_TEST_CLONES").is_some()
    }

    #[test]
    fn only_the_edits_are_added_to_a_clone_of_the_file() {
        let dir = Dir::new("append");
        let old: Vec<u8> = (0..300_000u32).flat_map(u32::to_le_bytes).collect();
        let mut new = old.clone();
        new.extend_from_slice(b"the edits");
        let path = dir.file("a.pdf", &old);
        let written = AtomicU64::new(0);
        let known = Stamp::at(&path).map(|s| (s, old.len()));
        let how = write_saved(&path, &new, known, &written).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), new);
        assert_eq!(dir.names(), ["a.pdf"], "nothing is left behind");
        assert_eq!(how, if clones() { How::Appended } else { how });
        assert_eq!(written.into_inner(), if how == How::Appended { 0 } else { new.len() as u64 });
    }

    /// Any doubt about the file on disk, and all of it is written.
    #[test]
    fn a_file_that_is_not_the_one_opened_is_written_whole() {
        let dir = Dir::new("doubt");
        let old = vec![b'a'; 200_000];
        let new = [&old[..], b"the edits"].concat();
        let path = dir.file("a.pdf", &old);
        let known = Stamp::at(&path).unwrap();
        // Another program wrote another file of the same length over it.
        std::fs::remove_file(&path).unwrap();
        let mut other = old.clone();
        other[100_000] = b'b';
        dir.file("a.pdf", &other);
        let write = |known| write_saved(&path, &new, Some(known), &AtomicU64::new(0)).unwrap();
        assert_eq!(write((known, old.len())), How::Whole);
        assert_eq!(std::fs::read(&path).unwrap(), new);
        // Its ends differ, though its version is the one expected.
        for at in [0, old.len() - 1] {
            let mut other = old.clone();
            other[at] = b'b';
            dir.file("a.pdf", &other);
            assert_eq!(write((Stamp::at(&path).unwrap(), old.len())), How::Whole);
            assert_eq!(std::fs::read(&path).unwrap(), new);
        }
        // Another length than the document says, and one longer than what is saved.
        dir.file("a.pdf", &old);
        assert_eq!(write((Stamp::at(&path).unwrap(), 10)), How::Whole);
        dir.file("a.pdf", &vec![b'a'; 300_000]);
        assert_eq!(write((Stamp::at(&path).unwrap(), 300_000)), How::Whole);
        assert_eq!(std::fs::read(&path).unwrap(), new);
        assert_eq!(dir.names(), ["a.pdf"]);
    }

    /// The app with `files` open, every save on its own thread.
    fn app(files: &[String]) -> Harness<'static, CleonPdfApp> {
        let files = files.to_vec();
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(move |_cc| {
            let mut app = CleonPdfApp::new();
            app.set_option("language", "en").unwrap();
            app.background_save_from = 0;
            files.iter().for_each(|f| app.open_path(f));
            app
        });
        h.run_steps(4);
        h
    }

    fn turn(h: &mut Harness<'static, CleonPdfApp>, tab: usize) {
        h.state_mut().active = Some(tab);
        h.state_mut().views[tab].select_pages(&[0]);
        assert!(h.state_mut().apply_edit(cleonpdf_engine::Edit::RotatePages { pages: vec![0], degrees: 90 }));
    }

    fn until(h: &mut Harness<'static, CleonPdfApp>, ready: impl Fn(&CleonPdfApp) -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !ready(h.state()) {
            assert!(std::time::Instant::now() < end, "{:?}", h.state().toast);
            h.step();
        }
    }

    fn rotation(path: &str) -> i64 {
        let mut s = cleonpdf_engine::Session::default();
        let id = s.open("a.pdf", None, Arc::new(std::fs::read(path).unwrap()), None).unwrap();
        i64::from(s.get(id).unwrap().info.pages[0].rotation)
    }

    #[test]
    fn a_large_file_is_saved_in_the_background_again_and_again() {
        let dir = Dir::new("background");
        let path = dir.file("a.pdf", &fixture(2));
        let mut h = app(std::slice::from_ref(&path));
        for turns in 1..=3 {
            turn(&mut h, 0);
            assert!(!h.state_mut().save_active(SaveTarget::InPlace), "it goes on in the background");
            assert_eq!(h.state().saving.len(), 1);
            until(&mut h, |app| app.saving.is_empty());
            let app = h.state();
            assert!(!app.session.get(app.views[0].id).unwrap().dirty);
            assert!(app.toast.as_ref().is_some_and(|(m, _)| m == "Saved a.pdf"), "{:?}", app.toast);
            assert_eq!(rotation(&path), 90 * turns);
        }
        // CleonPDF's own save is no change on disk.
        h.run_steps(30);
        assert!(!h.state().views[0].disk_changed && h.state().session.get(h.state().views[0].id).unwrap().can_undo().is_some());
        assert_eq!(dir.names(), ["a.pdf"]);
    }

    #[test]
    fn a_change_made_while_saving_is_kept_and_not_yet_saved() {
        let dir = Dir::new("meanwhile");
        let path = dir.file("a.pdf", &fixture(2));
        let mut h = app(std::slice::from_ref(&path));
        turn(&mut h, 0);
        h.state_mut().save_active(SaveTarget::InPlace);
        turn(&mut h, 0);
        until(&mut h, |app| app.saving.is_empty());
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        assert!(doc.dirty && doc.info.pages[0].rotation == 180);
        assert_eq!(rotation(&path), 90);
    }

    #[test]
    fn closing_and_quitting_wait_for_the_save() {
        let dir = Dir::new("closing");
        let files = [dir.file("a.pdf", &fixture(1)), dir.file("b.pdf", &fixture(1))];
        let mut h = app(&files);
        turn(&mut h, 0);
        h.state_mut().save_active(SaveTarget::InPlace);
        h.state_mut().request_close_tab(0);
        assert!(h.state().close_request.is_none(), "nothing is asked about a document that was just saved");
        assert_eq!((h.state().views.len(), rotation(&files[0])), (1, 90));
        // Save and quit: the window closes once the file is written.
        turn(&mut h, 0);
        h.state_mut().save_active(SaveTarget::InPlace);
        h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        h.step();
        assert!(h.state().close_request.is_none() && h.state().closing);
        assert_eq!(rotation(&files[1]), 90);
    }

    #[test]
    fn answering_save_to_the_quit_prompt_closes_each_document_once_written() {
        let dir = Dir::new("quit");
        let files = [dir.file("a.pdf", &fixture(1)), dir.file("b.pdf", &fixture(1))];
        let mut h = app(&files);
        for tab in 0..2 {
            turn(&mut h, tab);
        }
        h.state_mut().close_request = Some(CloseRequest::Quit);
        for _ in 0..2 {
            until(&mut h, |app| app.close_request.is_some());
            let ctx = h.ctx.clone();
            h.state_mut().resolve_close(&ctx, Some(true));
        }
        until(&mut h, |app| app.views.is_empty());
        assert_eq!(files.each_ref().map(|f| rotation(f)), [90, 90]);
    }

    #[test]
    fn a_save_that_fails_in_the_background_says_so_and_keeps_the_changes() {
        let dir = Dir::new("fails");
        let path = dir.file("a.pdf", &fixture(1));
        let mut h = app(std::slice::from_ref(&path));
        turn(&mut h, 0);
        h.state_mut().save_override = Some(dir.0.join("missing").join("a.pdf").to_string_lossy().into_owned());
        h.state_mut().save_active(SaveTarget::InPlace);
        until(&mut h, |app| app.saving.is_empty());
        let app = h.state();
        assert!(app.toast.as_ref().is_some_and(|(m, _)| m.starts_with("Couldn't save")), "{:?}", app.toast);
        let doc = app.session.get(app.views[0].id).unwrap();
        assert!(doc.dirty && doc.path.as_deref() == Some(path.as_str()));
    }
}
