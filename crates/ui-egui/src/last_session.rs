//! Reopen the files from the last session (Preferences ▸ Documents and view, #442): which files
//! were open when CleonPDF last closed and the active tab. Local only, like the recent-files list,
//! and kept only while the preference is on, as it is by default. Where the reader was in each file
//! is [`crate::reading`]'s to remember; the page here is for settings saved before it existed.

use serde::Serialize;

use crate::CleonPdfApp;

/// More files than anyone keeps open. Settings are untrusted, so a longer list is cut here.
pub const MAX_FILES: usize = 64;

/// The files open when CleonPDF last closed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct LastSession {
    pub files: Vec<SessionFile>,
    /// The path of the tab that was active.
    pub active: Option<String>,
}

/// One open file and where the reader was in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct SessionFile {
    /// Absolute, so a file opened from the command line by a relative path is found again.
    pub path: String,
    /// The page the tab showed (0-based).
    pub page: usize,
}

impl LastSession {
    /// Read what [`CleonPdfApp::persist`] wrote. Malformed entries are skipped and the list is
    /// capped at [`MAX_FILES`].
    pub(crate) fn from_json(v: &serde_json::Value) -> Self {
        let files = v["files"]
            .as_array()
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| {
                        let path = f["path"].as_str().filter(|p| !p.is_empty())?.to_string();
                        // `go_to_page` clamps a page past the end.
                        let page = f["page"].as_u64().and_then(|p| usize::try_from(p).ok()).unwrap_or(0);
                        Some(SessionFile { path, page })
                    })
                    .take(MAX_FILES)
                    .collect()
            })
            .unwrap_or_default();
        Self { files, active: v["active"].as_str().map(str::to_string) }
    }
}

/// `path` made absolute against the current directory, without resolving links (and without
/// Windows' `\\?\` prefix, which `canonicalize` adds).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn absolute(path: &str) -> String {
    std::path::absolute(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

impl CleonPdfApp {
    /// The files open now. Documents that were never saved to a file are left out (crash
    /// recovery keeps their unsaved work), and so is everything on the web, which has no paths.
    pub(crate) fn open_session(&self) -> LastSession {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = |v: &crate::DocView| self.session.get(v.id).and_then(|d| d.path.as_deref()).map(absolute);
            // Files still waiting for their password count as open: quitting before answering
            // must not lose them, nor the order of the tabs.
            let locked = || self.prompts().filter(|p| p.recovered.is_none());
            let views = self.views.iter().filter_map(|v| Some(SessionFile { path: path(v)?, page: v.current }));
            let waiting = locked().filter_map(|p| Some(SessionFile { path: absolute(p.path.as_deref()?), page: 0 }));
            let mut files: Vec<SessionFile> = views.chain(waiting).take(MAX_FILES).collect();
            if !self.reopening.is_empty() {
                files.sort_by_key(|f| self.reopening.iter().position(|p| *p == f.path).unwrap_or(usize::MAX));
            }
            let front = locked().filter(|p| p.activate).filter_map(|p| p.path.as_deref().map(absolute)).find(|p| self.reopening.contains(p));
            let active = front.or_else(|| self.active.and_then(|i| self.views.get(i)).and_then(path));
            LastSession { files, active }
        }
        #[cfg(target_arch = "wasm32")]
        LastSession::default()
    }

    /// What to save as the last session: the files open when the quit began, while it goes
    /// through the unsaved tabs (they close one by one) and once the app is really quitting,
    /// else the files open now.
    pub(crate) fn session_to_save(&self) -> LastSession {
        match &self.quit_session {
            Some(s) if self.allow_quit || self.close_request == Some(crate::CloseRequest::Quit) => s.clone(),
            _ => self.open_session(),
        }
    }

    /// A quit is about to close its first tab: remember everything that is still open.
    pub(crate) fn note_quit_session(&mut self) {
        if self.quit_session.is_none() {
            self.quit_session = Some(self.open_session());
        }
    }

    /// The quit was cancelled, or a new one begins: what is open now is the session again.
    pub(crate) fn forget_quit_session(&mut self) {
        self.quit_session = None;
    }

    /// At startup, with the preference on: reopen the last session's files where the
    /// reader left them and bring its active tab forward. Files that are gone are skipped, and so are
    /// `skip` (files the app is about to open anyway, e.g. from the command line) and documents
    /// the Recovery dialog offers, so neither opens twice.
    ///
    /// A file that was moved or renamed is looked for ([`Self::find_moved_file`]). Encrypted files
    /// ask for their passwords one after the other, and take their tab's old place.
    pub fn reopen_last_files(&mut self, skip: &[String]) {
        let last = std::mem::take(&mut self.last_session);
        #[cfg(not(target_arch = "wasm32"))]
        if self.reopen_last_session && !last.files.is_empty() {
            if self.reopening_is_unsafe() {
                log::warn!("the last starts ended early: the files that were open stay closed this time");
                return;
            }
            let skip: Vec<String> =
                skip.iter().map(|p| absolute(p)).chain(self.recoverable.iter().filter_map(|m| m.path.as_deref().map(absolute))).collect();
            let mut active = None;
            for f in &last.files {
                let mut f = f.clone();
                let was_active = last.active.as_ref() == Some(&f.path);
                if !std::path::Path::new(&f.path).is_file()
                    && let Some(moved) = self.find_moved_file(&f.path)
                {
                    f.path = moved;
                }
                let open = |app: &Self| {
                    app.views.iter().any(|v| app.session.get(v.id).and_then(|d| d.path.as_deref()).map(absolute).as_deref() == Some(f.path.as_str()))
                };
                if skip.contains(&f.path) || !std::path::Path::new(&f.path).is_file() || open(self) {
                    continue;
                }
                let before = self.views.len();
                self.open_path(&f.path);
                self.reopening.push(f.path.clone());
                if let Some(prompt) = self.newest_prompt().filter(|p| p.path.as_deref() == Some(f.path.as_str())) {
                    // Unlocked, only the tab that was in front comes to the front.
                    prompt.activate = was_active;
                }
                if self.views.len() > before
                    && let Some(view) = self.views.last_mut()
                {
                    if f.page > 0 && !view.has_restored_position() {
                        view.go_to_page(f.page);
                    }
                    if was_active {
                        active = Some(self.views.len() - 1);
                    }
                }
            }
            if active.is_some() {
                self.active = active;
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (last, skip);
    }

    /// Put the reopened files' tabs in the order they had, among the places they take now.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn order_reopened_tabs(&mut self) {
        if self.reopening.is_empty() {
            return;
        }
        let rank = |app: &Self, i: usize| {
            let path = app.views.get(i).and_then(|v| app.session.get(v.id)).and_then(|d| d.path.as_deref()).map(absolute)?;
            app.reopening.iter().position(|p| *p == path)
        };
        let slots: Vec<usize> = (0..self.views.len()).filter(|i| rank(self, *i).is_some()).collect();
        for (n, &slot) in slots.iter().enumerate() {
            // The lowest rank among the slots not settled yet goes here.
            if let Some(&from) = slots.iter().skip(n).min_by_key(|i| rank(self, **i))
                && from != slot
            {
                let active = self.active;
                self.views.swap(slot, from);
                self.active = match active {
                    Some(a) if a == slot => Some(from),
                    Some(a) if a == from => Some(slot),
                    other => other,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_sessions_are_skipped_and_capped() {
        let v = serde_json::json!({
            "files": [{"path": 5}, {"path": ""}, "x", {"path": "/a.pdf", "page": -3}, {"path": "/b.pdf", "page": 1e300}, {"path": "/c.pdf", "page": 7}],
            "active": 3,
        });
        let s = LastSession::from_json(&v);
        let pages: Vec<(&str, usize)> = s.files.iter().map(|f| (f.path.as_str(), f.page)).collect();
        assert_eq!(pages, [("/a.pdf", 0), ("/b.pdf", 0), ("/c.pdf", 7)]);
        assert_eq!(s.active, None);
        let many: Vec<serde_json::Value> = (0..1000).map(|i| serde_json::json!({"path": format!("/{i}.pdf")})).collect();
        assert_eq!(LastSession::from_json(&serde_json::json!({"files": many})).files.len(), MAX_FILES);
        assert_eq!(LastSession::from_json(&serde_json::json!("garbage")), LastSession::default());
    }
}
