//! Create PDF from Office documents (Word, Excel, PowerPoint, OpenDocument, RTF) through
//! LibreOffice, run as an external program when it is installed (Acrobat's Create PDF from a
//! file). Nothing of LibreOffice is linked or bundled: CleonPDF starts `soffice --headless
//! --convert-to pdf` on a private copy of the file and reads back the PDF it writes.
//!
//! Each conversion runs in a fresh folder of its own, readable only by the user, with a fresh
//! LibreOffice profile in it. That keeps it apart from a LibreOffice the user has open (which
//! would otherwise take the job over and fail it) and from the user's own settings. The profile
//! turns macros off and blocks links to untrusted locations, so a document can't run code or load
//! images from the network while it is converted. The folder is removed afterwards, whatever
//! happened.

use crate::CreateError;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The extensions Create PDF converts through LibreOffice. Macro-enabled formats (`.docm`,
/// `.xlsm`, `.pptm`) are left out on purpose.
pub const OFFICE: [&str; 10] = ["docx", "doc", "odt", "rtf", "xlsx", "xls", "ods", "pptx", "ppt", "odp"];

/// The environment variable that names the LibreOffice program (`soffice`) to use, when it is
/// not in a standard place or on the `PATH`.
pub const SOFFICE_ENV: &str = "CLEONPDF_SOFFICE";

/// How long one conversion may take before it is stopped.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);

/// The largest PDF read back from LibreOffice (as for every other input).
#[cfg(not(target_arch = "wasm32"))]
const MAX_OUTPUT: u64 = 512 << 20;

/// How much of LibreOffice's error output a failure quotes.
#[cfg(not(target_arch = "wasm32"))]
const MAX_STDERR: usize = 400;

/// The lowercase extension of `name` when it is one of [`OFFICE`].
fn office_extension(name: &str) -> Option<&'static str> {
    let (_, ext) = name.rsplit_once('.')?;
    OFFICE.iter().copied().find(|e| e.eq_ignore_ascii_case(ext))
}

/// Whether `bytes` named `name` looks like an Office document Create PDF converts: the name has
/// one of the [`OFFICE`] extensions and the bytes start the way that format does (a ZIP package,
/// an OLE compound file, or RTF). Both must agree, so a text file renamed `.docx` stays refused.
pub fn is_office(name: &str, bytes: &[u8]) -> bool {
    const ZIP: &[u8] = b"PK\x03\x04";
    const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
    match office_extension(name) {
        Some("docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp") => bytes.starts_with(ZIP),
        Some("doc" | "xls" | "ppt") => bytes.starts_with(OLE),
        Some("rtf") => bytes.starts_with(b"{\\rtf"),
        _ => false,
    }
}

/// The LibreOffice program to run: [`SOFFICE_ENV`] when it is set, else the first `soffice` (or
/// `libreoffice`) found in the standard install places and on the `PATH`. `None` when there is
/// none, or on the web.
pub fn find_libreoffice() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(p) = std::env::var_os(SOFFICE_ENV).filter(|p| !p.is_empty()) {
            return Some(PathBuf::from(p));
        }
        let mut places: Vec<PathBuf> = Vec::new();
        if cfg!(target_os = "macos") {
            places.push("/Applications/LibreOffice.app/Contents/MacOS/soffice".into());
            if let Some(home) = std::env::var_os("HOME") {
                places.push(Path::new(&home).join("Applications/LibreOffice.app/Contents/MacOS/soffice"));
            }
        }
        if cfg!(windows) {
            for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
                if let Some(dir) = std::env::var_os(var) {
                    places.push(Path::new(&dir).join("LibreOffice").join("program").join("soffice.exe"));
                }
            }
        }
        let names: &[&str] = if cfg!(windows) { &["soffice.exe"] } else { &["soffice", "libreoffice"] };
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                places.extend(names.iter().map(|n| dir.join(n)));
            }
        }
        if cfg!(all(unix, not(target_os = "macos"))) {
            places.push("/usr/lib/libreoffice/program/soffice".into());
            places.push("/opt/libreoffice/program/soffice".into());
        }
        places.into_iter().find(|p| p.is_file())
    }
}

/// The message for a machine without LibreOffice.
fn unavailable(name: &str) -> CreateError {
    CreateError::NoConverter(format!(
        "{name}: creating a PDF from Office documents needs LibreOffice, which was not found. Install it from libreoffice.org, or set {SOFFICE_ENV} to its soffice program"
    ))
}

/// Convert an Office document to PDF with the LibreOffice found by [`find_libreoffice`].
pub fn from_office(name: &str, bytes: &[u8]) -> Result<Vec<u8>, CreateError> {
    let program = find_libreoffice().ok_or_else(|| unavailable(name))?;
    from_office_with(&program, name, bytes, DEFAULT_TIMEOUT)
}

/// [`from_office`] with a given program and time limit.
pub fn from_office_with(program: &Path, name: &str, bytes: &[u8], timeout: Duration) -> Result<Vec<u8>, CreateError> {
    let ext = office_extension(name).ok_or_else(|| CreateError::Invalid(format!("{name}: not an Office document ({})", OFFICE.join(", "))))?;
    if !is_office(name, bytes) {
        return Err(CreateError::Invalid(format!("{name}: the file is not a .{ext} document")));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (program, timeout);
        Err(CreateError::NoConverter(format!("{name}: creating a PDF from Office documents needs LibreOffice, which the web version can't run")))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        run(program, name, ext, bytes, timeout)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(program: &Path, name: &str, ext: &str, bytes: &[u8], timeout: Duration) -> Result<Vec<u8>, CreateError> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    let fail = |m: String| CreateError::Office(format!("{name}: {m}"));
    let work = Workdir::new().map_err(|e| fail(format!("couldn't make a private folder for the conversion: {e}")))?;
    let (input, out, profile) = (work.0.join(format!("source.{ext}")), work.0.join("out"), work.0.join("profile"));
    std::fs::create_dir(&out).map_err(|e| fail(e.to_string()))?;
    std::fs::create_dir_all(profile.join("user")).map_err(|e| fail(e.to_string()))?;
    std::fs::write(profile.join("user").join("registrymodifications.xcu"), PROFILE).map_err(|e| fail(e.to_string()))?;
    std::fs::write(&input, bytes).map_err(|e| fail(e.to_string()))?;
    let stderr_path = work.0.join("stderr.txt");
    let stderr = std::fs::File::create(&stderr_path).map_err(|e| fail(e.to_string()))?;
    let mut child = Command::new(program)
        .args(["--headless", "--invisible", "--norestore", "--nolockcheck", "--nodefault", "--nologo", "--nofirststartwizard"])
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .args(["--convert-to", "pdf", "--outdir"])
        .arg(&out)
        .arg(&input)
        .current_dir(&work.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(|e| fail(format!("couldn't start LibreOffice ({}): {e}", program.display())))?;
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(format!("LibreOffice took longer than {} s and was stopped", timeout.as_secs())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(format!("couldn't wait for LibreOffice: {e}")));
            }
        }
    };
    let pdf = out.join("source.pdf");
    let mut data = Vec::new();
    let read = std::fs::File::open(&pdf).and_then(|f| f.take(MAX_OUTPUT.saturating_add(1)).read_to_end(&mut data));
    if read.is_err() || data.is_empty() {
        let said = stderr_tail(&stderr_path);
        let why = if status.success() { "LibreOffice wrote no PDF".to_string() } else { format!("LibreOffice failed ({status})") };
        return Err(fail(if said.is_empty() {
            format!("{why}; the file may be damaged or protected by a password")
        } else {
            format!("{why}: {said}")
        }));
    }
    if u64::try_from(data.len()).unwrap_or(u64::MAX) > MAX_OUTPUT {
        return Err(fail("the PDF LibreOffice wrote is larger than 512 MiB".into()));
    }
    if !data.starts_with(b"%PDF-") {
        return Err(fail("LibreOffice wrote something that is not a PDF".into()));
    }
    Ok(data)
}

/// The last part of LibreOffice's error output, on one line.
#[cfg(not(target_arch = "wasm32"))]
fn stderr_tail(path: &Path) -> String {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = line.chars().collect();
    chars.get(chars.len().saturating_sub(MAX_STDERR)..).map(|c| c.iter().collect()).unwrap_or_default()
}

/// A `file://` URL for a local path, as LibreOffice's `-env:UserInstallation` takes it: forward
/// slashes, a leading slash before a drive letter, and every byte outside the unreserved set
/// percent-encoded (spaces and non-ASCII names in a user's temporary folder included).
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from("file://");
    if !text.starts_with('/') {
        url.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':') {
            url.push(char::from(b));
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// A fresh folder only the user can open, removed when dropped.
#[cfg(not(target_arch = "wasm32"))]
struct Workdir(PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl Workdir {
    fn new() -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let mut last = None;
        for _ in 0..16 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("cleonpdf-office-{}-{nanos:x}-{n}", std::process::id()));
            #[cfg_attr(not(unix), allow(unused_mut))] // only Unix sets a mode
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                builder.mode(0o700);
            }
            // `create` refuses a folder that already exists, so one left (or planted) at the
            // same name is never used.
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no folder name was free")))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Workdir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The settings of the private LibreOffice profile: macros never run, links to locations that
/// aren't trusted (none are) are blocked, and no update check is made.
const PROFILE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments"><prop oor:name="AutoCheckEnabled" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_files_are_recognised_by_name_and_bytes_together() {
        assert!(is_office("Report.DOCX", b"PK\x03\x04rest"));
        assert!(is_office("a.odp", b"PK\x03\x04"));
        assert!(is_office("old.xls", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1...."));
        assert!(is_office("memo.rtf", b"{\\rtf1\\ansi hello}"));
        assert!(!is_office("notes.docx", b"just text"), "a text file renamed .docx");
        assert!(!is_office("macro.docm", b"PK\x03\x04"), "macro-enabled formats are left out");
        assert!(!is_office("archive.zip", b"PK\x03\x04"));
        assert!(!is_office("docx", b"PK\x03\x04"), "no extension");
        assert!(!is_office("a.doc", b""));
    }

    #[test]
    fn file_urls_encode_spaces_drive_letters_and_non_ascii() {
        assert_eq!(file_url(Path::new("/tmp/a b/é")), "file:///tmp/a%20b/%C3%A9");
        assert_eq!(file_url(Path::new("C:\\Users\\Ann Lee\\Temp")), "file:///C:/Users/Ann%20Lee/Temp");
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_crash() {
        let _serial = serial();
        let missing = Path::new("/nonexistent/cleonpdf-no-soffice");
        let e = from_office_with(missing, "a.docx", b"PK\x03\x04", Duration::from_secs(5)).unwrap_err();
        assert!(matches!(&e, CreateError::Office(m) if m.contains("couldn't start LibreOffice")), "{e:?}");
        let e = from_office_with(missing, "a.docx", b"not a zip", Duration::from_secs(5)).unwrap_err();
        assert!(matches!(&e, CreateError::Invalid(m) if m.contains("not a .docx document")), "{e:?}");
    }

    /// Held by every test here that writes a stand-in program or starts one. A program written
    /// while another thread forks can't be started until that child has exec'd (its copy of the
    /// still-open file makes Linux answer "Text file busy", seen on CI), so writing and starting
    /// programs take turns.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static SPAWNS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SPAWNS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A stand-in for LibreOffice: a shell script that does what `script` says with the
    /// arguments it gets (`$9` is the output folder, `$10` the input, as `run` passes them).
    #[cfg(unix)]
    fn fake(script: &str) -> (tempdir::Dir, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempdir::Dir::new();
        let path = dir.0.join("soffice");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, path)
    }

    #[cfg(unix)]
    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                // Kept until this guard drops, then removed like the converter's own folders.
                let w = super::super::Workdir::new().unwrap();
                let path = w.0.clone();
                std::mem::forget(w);
                Self(path)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_pdf_written_by_the_converter_is_returned_and_its_folder_removed() {
        let _serial = serial();
        // The output folder and the input follow `--outdir`; the profile and the profile settings
        // are already in place.
        let (_d, program) = fake(
            r#"out=""; input=""; prev=""
for a in "$@"; do if [ "$prev" = "--outdir" ]; then out="$a"; fi; prev="$a"; input="$a"; done
case "$*" in *-env:UserInstallation=file://*) ;; *) exit 3;; esac
grep -q DisableMacrosExecution "$(dirname "$out")/profile/user/registrymodifications.xcu" || exit 4
pwd > "$(dirname "$0")/cwd"
printf '%%PDF-1.7\nfake from %s\n' "$(basename "$input")" > "$out/source.pdf""#,
        );
        let pdf = from_office_with(&program, "Quarter Report.docx", b"PK\x03\x04", Duration::from_secs(20)).unwrap();
        assert_eq!(pdf, b"%PDF-1.7\nfake from source.docx\n");
        let cwd = std::fs::read_to_string(program.with_file_name("cwd")).unwrap();
        assert!(!Path::new(cwd.trim()).exists(), "the private folder is removed: {cwd}");
    }

    #[cfg(unix)]
    #[test]
    fn a_converter_that_writes_nothing_says_why() {
        let _serial = serial();
        let (_d, program) = fake("echo 'Error: source file could not be loaded' >&2; exit 1");
        let e = from_office_with(&program, "a.xlsx", b"PK\x03\x04", Duration::from_secs(20)).unwrap_err();
        assert!(matches!(&e, CreateError::Office(m) if m.contains("LibreOffice failed") && m.contains("could not be loaded")), "{e:?}");
        let (_d, program) = fake("exit 0");
        let e = from_office_with(&program, "a.xlsx", b"PK\x03\x04", Duration::from_secs(20)).unwrap_err();
        assert!(matches!(&e, CreateError::Office(m) if m.contains("wrote no PDF")), "{e:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_converter_that_writes_something_else_is_refused() {
        let _serial = serial();
        let (_d, program) =
            fake(r#"for a in "$@"; do if [ "$prev" = "--outdir" ]; then out="$a"; fi; prev="$a"; done; echo hello > "$out/source.pdf""#);
        let e = from_office_with(&program, "a.pptx", b"PK\x03\x04", Duration::from_secs(20)).unwrap_err();
        assert!(matches!(&e, CreateError::Office(m) if m.contains("not a PDF")), "{e:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_converter_that_hangs_is_stopped() {
        let _serial = serial();
        let (_d, program) = fake("exec sleep 30");
        let started = std::time::Instant::now();
        let e = from_office_with(&program, "a.odt", b"PK\x03\x04", Duration::from_millis(300)).unwrap_err();
        assert!(matches!(&e, CreateError::Office(m) if m.contains("took longer")), "{e:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "stopped, not waited out");
    }

    /// The real LibreOffice, when it is installed (skipped otherwise): a Word document becomes a
    /// PDF with its text, and a linked image on a local server is not fetched.
    #[test]
    fn libreoffice_converts_a_word_document_without_fetching_its_links() {
        let _serial = serial();
        let Some(program) = find_libreoffice() else {
            assert!(std::env::var_os("CLEONPDF_REQUIRE_LIBREOFFICE").is_none(), "CLEONPDF_REQUIRE_LIBREOFFICE is set but LibreOffice was not found");
            eprintln!("skipped: LibreOffice is not installed");
            return;
        };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let port = server.local_addr().unwrap().port();
        let docx = crate::tests::docx_with_linked_image("Quarterly figures", &format!("http://127.0.0.1:{port}/linked.png"));
        let pdf = from_office_with(&program, "figures.docx", &docx, DEFAULT_TIMEOUT).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let doc = cleonpdf_cos::Document::open(std::sync::Arc::new(pdf)).unwrap();
        assert_eq!(crate::tests::pages(&doc).len(), 1);
        assert!(server.accept().is_err(), "LibreOffice connected to the linked image's server");
    }
}
