//! cleonpdf-ocr — Scan & OCR ▸ Recognize text (L4).
//!
//! Recognition runs the PP-OCR models (PaddleOCR, Apache-2.0, fetched by `cargo xtask models`; see
//! ATTRIBUTION.toml) on the rten runtime: one finds the lines of text, another reads them
//! ([`reader`]) in the languages of [`LANGUAGES`]. The caller renders a page to pixels;
//! [`Ocr::recognize`] finds the words in them, and [`text_layer`] turns words placed in user space
//! into page content: invisible text (rendering mode 3) over each word, so the page becomes a
//! searchable image (Acrobat's "Searchable Image (Exact)": the image is left untouched).
//!
//! A page scanned sideways or upside down is turned upright for reading first ([`Turn`]), and one
//! scanned at a slant is straightened ([`Deskew`]).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

mod alphabet;
pub mod deskew;
mod languages;
pub mod lines;
pub mod orient;
pub mod reader;
pub use deskew::Deskew;
pub use languages::{LANGUAGES, Language, Script};
pub use orient::Turn;

pub use cleonpdf_fonts::helvetica_width;

/// The model that finds lines of text in any script, as named in ATTRIBUTION.toml. The ones that
/// read them are named by [`Script::files`].
pub const FINDER_MODEL: &str = "ppocrv6-tiny-det.onnx";

#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    /// Shown to end users (release packages ship the models; a source build fetches them with
    /// `cargo xtask models`). The UI catalogs key this exact text.
    #[error("the text recognition models are not installed (reinstall CleonPDF, or set CLEONPDF_MODELS to the folder that holds them)")]
    NoModels,
    #[error("loading {0}: {1}")]
    Load(String, String),
    #[error("text recognition failed: {0}")]
    Recognize(String),
    #[error("the image is empty")]
    EmptyImage,
    #[error("text can't be recognized in the language {0:?}")]
    Language(String),
}

/// A folder that holds the models.
#[derive(Clone, Debug, PartialEq)]
pub struct Models {
    dir: PathBuf,
}

impl Models {
    /// The models in `dir`, if the ones that `script` needs are there.
    pub fn in_dir(dir: &Path, script: Script) -> Option<Models> {
        let (model, characters) = script.files();
        [FINDER_MODEL, model, characters].iter().all(|f| dir.join(f).is_file()).then(|| Models { dir: dir.to_path_buf() })
    }

    /// Look for the models that read `script`: in `$CLEONPDF_MODELS`, then where the release
    /// packages install them beside the executable ([`Models::dirs_beside_exe`]), then in the
    /// source tree's `assets/models/`.
    pub fn find(script: Script) -> Option<Models> {
        Self::search_dirs().iter().find_map(|d| Self::in_dir(d, script))
    }

    /// The directories [`Models::find`] looks in, in order.
    pub fn search_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(d) = std::env::var_os("CLEONPDF_MODELS") {
            dirs.push(PathBuf::from(d));
        }
        if let Some(exe) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            dirs.extend(Self::dirs_beside_exe(&exe));
        }
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models"));
        dirs
    }

    /// Where the release packages put the models, relative to the directory holding the
    /// executable (packaging/*):
    /// - `models/` beside it: the Windows MSI and portable zip;
    /// - `../Resources/models`: the macOS app bundle (`Contents/MacOS` → `Contents/Resources`);
    /// - `../share/cleonpdf/models`: the FHS-style trees (`bin/` → `share/`) of the Linux
    ///   deb/rpm/tar.gz/AppImage/Flatpak and the FreeBSD tarball, wherever they are installed.
    pub fn dirs_beside_exe(exe_dir: &Path) -> Vec<PathBuf> {
        vec![exe_dir.join("models"), exe_dir.join("../Resources/models"), exe_dir.join("../share/cleonpdf/models")]
    }
}

/// A recognised word: its text and its box in image pixels `[left, top, right, bottom]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
    /// It is written from top to bottom.
    pub down: bool,
}

/// A recognised line of words, in reading order.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Line {
    pub words: Vec<Word>,
}

impl Line {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

/// A loaded recogniser for one language. Loading takes a moment; keep one and reuse it.
pub struct Ocr {
    finder: Arc<reader::Finder>,
    reader: Arc<reader::Reader>,
    language: &'static Language,
}

impl Ocr {
    /// Load the models that read `language` (a code of [`LANGUAGES`]).
    pub fn load(models: &Models, language: &str) -> Result<Ocr, OcrError> {
        let language = Language::find(language).ok_or_else(|| OcrError::Language(language.into()))?;
        let (model, characters) = language.script.files();
        Ok(Ocr {
            finder: Arc::new(reader::Finder::load(&models.dir.join(FINDER_MODEL))?),
            reader: Arc::new(reader::Reader::load(&models.dir.join(model), &models.dir.join(characters))?),
            language,
        })
    }

    /// Load the models found by [`Models::find`].
    pub fn find(language: &str) -> Result<Ocr, OcrError> {
        let script = Language::find(language).ok_or_else(|| OcrError::Language(language.into()))?.script;
        Self::load(&Models::find(script).ok_or(OcrError::NoModels)?, language)
    }

    /// The same models for another language, if they read it.
    pub fn with_language(&self, language: &str) -> Option<Ocr> {
        let language = Language::find(language).filter(|l| l.script.files() == self.language.script.files())?;
        Some(Ocr { finder: self.finder.clone(), reader: self.reader.clone(), language })
    }

    pub fn language(&self) -> &'static Language {
        self.language
    }

    /// The lines of text in a grey, RGB or RGBA image, `width` × `height` pixels, not yet read.
    pub fn find_lines<'a>(&self, pixels: &'a [u8], width: u32, height: u32) -> Result<reader::Found<'a>, OcrError> {
        self.finder.find(pixels, width, height)
    }

    /// How far the text of the image is turned, in clockwise quarter turns (0 to 3), told from which
    /// way its lines run and by reading a few of them. `None` when that can't be told. A page written
    /// in columns from top to bottom is not turned.
    pub fn turn(&self, found: &reader::Found) -> Result<Option<u8>, OcrError> {
        let Some(upside_down) = self.reader.upside_down(found)? else { return Ok(None) };
        let down = lines::in_columns(&found.boxes);
        let written = down && self.language.script.has_columns() && self.reader.is_written_down(found, upside_down)?;
        Ok(Some(u8::from(down && !written) + if upside_down { 2 } else { 0 }))
    }

    /// Read the lines found.
    pub fn read(&self, found: &reader::Found) -> Result<Vec<Line>, OcrError> {
        self.reader.read(found, self.language)
    }

    /// Recognise the text in a grey, RGB or RGBA image, `width` × `height` pixels: its lines, in
    /// reading order.
    pub fn recognize(&self, pixels: &[u8], width: u32, height: u32) -> Result<Vec<Line>, OcrError> {
        self.read(&self.find_lines(pixels, width, height)?)
    }
}

/// A word placed on a page, in PDF user space: the bottom-left corner of its box, and the
/// vectors along its bottom edge (`across`, left → right as read) and its left edge (`up`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedWord {
    pub text: String,
    pub origin: [f64; 2],
    pub across: [f64; 2],
    pub up: [f64; 2],
}

impl PlacedWord {
    /// Place a pixel-space word with `to_user`, which maps an image pixel (x right, y down) to
    /// user space.
    pub fn place(word: &Word, to_user: impl Fn(f32, f32) -> [f64; 2]) -> PlacedWord {
        let [l, t, r, b] = word.rect;
        // The start and end of the word's foot, and the start of its head. A word written down the
        // page lies on its side, its foot to the left.
        let (o, br, tl) = if word.down { (to_user(l, t), to_user(l, b), to_user(r, t)) } else { (to_user(l, b), to_user(r, b), to_user(l, t)) };
        PlacedWord { text: word.text.clone(), origin: o, across: [br[0] - o[0], br[1] - o[1]], up: [tl[0] - o[0], tl[1] - o[1]] }
    }
}

/// Helvetica's ascender and descender (em fractions): a word box spans about this much.
const BOX_EM: f64 = 0.93;
const DESCENT: f64 = 0.21;
/// Helvetica's cap height and x-height (em fractions).
const CAP_HEIGHT: f64 = 0.718;
const X_HEIGHT: f64 = 0.523;

/// How far the ink of an ideograph reaches above and below the baseline (em fractions).
const SQUARE_TOP: f64 = 0.84;
const SQUARE_BOTTOM: f64 = -0.08;

/// How far `text`'s ink reaches above and below the baseline, in em fractions: a word box is
/// tight around the ink, so "DT" spans the cap height only, "sun" the x-height, and "gap" reaches
/// down to the descender. Text without letters or digits keeps the full ascender-descender span.
fn ink_extent(text: &str) -> (f64, f64) {
    if !text.chars().any(char::is_alphanumeric) {
        return (BOX_EM - DESCENT, -DESCENT);
    }
    // Ideographs, kana and Hangul fill most of their square.
    let square = |c: char| cleonpdf_fonts::kinsoku::wide(c) || ('\u{AC00}'..='\u{D7A3}').contains(&c);
    if text.chars().any(square) {
        return (SQUARE_TOP, SQUARE_BOTTOM);
    }
    // Of the small Cyrillic and Greek letters most are as high as an x; accented letters are all tall.
    let small =
        |c: char| matches!(c, 'а'..='я' | 'ѐ'..='џ') && !"бёйђѓіїјћќѐѝўф".contains(c) || "ґғқңөұүәҳ".contains(c) || "αγεηικμνοπρσςτυχωµ".contains(c);
    let tall = text.chars().any(|c| {
        c.is_uppercase() || c.is_ascii_digit() || "bdfhijklt!?/\\()[]{}|'\"#$%&@".contains(c) || (c.is_alphabetic() && !c.is_ascii() && !small(c))
    });
    let low = text.chars().any(|c| "gjpqy()[]{}|_друјфцщџқңұүβγζημµξρςφχψ".contains(c));
    (if tall { CAP_HEIGHT } else { X_HEIGHT }, if low { -DESCENT } else { 0.0 })
}

fn num(v: f64) -> String {
    let s = format!("{:.4}", if v.abs() < 1e-9 { 0.0 } else { v });
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// The text layer of a page: its content, and what its font must hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayer {
    pub content: Vec<u8>,
    /// The characters written in the font named by the caller, in the order of their codes
    /// ([`cleonpdf_fonts::invisible::code`]). Empty when the page needs no such font.
    pub characters: Vec<char>,
}

/// Page content that writes `words` as invisible text, each word stretched to its box so selection
/// and search highlight the right place. Words that standard Helvetica (WinAnsiEncoding) can hold
/// are written in `/PCHelv`, the others in `/{font}`, a [`cleonpdf_fonts::invisible`] font of
/// [`TextLayer::characters`]. Marked content `/OCR`, so it can be told apart from the page's own
/// text.
pub fn text_layer(words: &[PlacedWord], font: &str) -> TextLayer {
    use cleonpdf_fonts::invisible;
    let western = |w: &PlacedWord| cleonpdf_fonts::first_non_win_ansi(&w.text).is_none();
    let characters: Vec<char> = {
        let all: std::collections::BTreeSet<char> = words.iter().filter(|w| !western(w)).flat_map(|w| w.text.chars()).collect();
        all.into_iter().take(invisible::MAX_CHARS).collect()
    };
    let mut out = b"/OCR BMC\nBT\n3 Tr\n/PCHelv 1 Tf\n".to_vec();
    let mut in_helvetica = true;
    for w in words {
        let helvetica = western(w);
        let width = if helvetica { helvetica_width(&w.text, 1.0) } else { invisible::width(&w.text) };
        let height = w.up[0].hypot(w.up[1]);
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let text = if helvetica {
            cleonpdf_fonts::literal(&cleonpdf_fonts::win_ansi(&w.text))
        } else {
            let codes = w.text.chars().filter_map(|c| characters.binary_search(&c).ok().and_then(invisible::code));
            format!("<{}>", codes.map(|c| format!("{c:04X}")).collect::<String>()).into_bytes()
        };
        if helvetica != in_helvetica {
            out.extend_from_slice(format!("/{} 1 Tf\n", if helvetica { "PCHelv" } else { font }).as_bytes());
            in_helvetica = helvetica;
        }
        // The em square: the word's own ink (cap height or x-height, descenders or not) spans the
        // box, so the text is as tall as the scanned word; its width is stretched to fit the word.
        let (top, bottom) = ink_extent(&w.text);
        let em = [w.up[0] / (top - bottom), w.up[1] / (top - bottom)];
        let ax = [w.across[0] / width, w.across[1] / width];
        let o = [w.origin[0] - em[0] * bottom, w.origin[1] - em[1] * bottom];
        let m = [ax[0], ax[1], em[0], em[1], o[0], o[1]];
        let nums: Vec<String> = m.iter().map(|v| num(*v)).collect();
        out.extend_from_slice(nums.join(" ").as_bytes());
        out.extend_from_slice(b" Tm ");
        out.extend(text);
        out.extend_from_slice(b" Tj\n");
    }
    out.extend_from_slice(b"ET\nEMC\n");
    TextLayer { content: out, characters }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_words_through_the_mapping() {
        // 2 pixels per point, page 612 × 792, y flipped.
        let to_user = |x: f32, y: f32| [x as f64 / 2.0, 792.0 - y as f64 / 2.0];
        let w = PlacedWord::place(&Word { text: "Hello".into(), rect: [100.0, 200.0, 300.0, 240.0], down: false }, to_user);
        assert_eq!(w.origin, [50.0, 672.0]);
        assert_eq!(w.across, [100.0, 0.0]);
        assert_eq!(w.up, [0.0, 20.0]);
    }

    /// Words Helvetica can't hold are written in the caller's font, by code, and the rest stays in
    /// Helvetica; nothing is written as `?`.
    #[test]
    fn words_beyond_western_europe_use_the_unicode_font() {
        let word = |text: &str| PlacedWord { text: text.into(), origin: [0.0, 0.0], across: [30.0, 0.0], up: [0.0, 9.0] };
        let layer = text_layer(&[word("città"), word("łza"), word("źle"), word("ok")], "PCText0");
        assert_eq!(
            layer.characters,
            ['a', 'e', 'l', 'z', 'ź', 'ł'].into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>()
        );
        let s = String::from_utf8_lossy(&layer.content).into_owned();
        // Sorted: a e l z ł ź.
        let order = ["/PCHelv 1 Tf", "(citt", "/PCText0 1 Tf", "<000500040001>", "<000600030002>", "/PCHelv 1 Tf", "(ok)"];
        let mut at = 0;
        for part in order {
            at += s[at..].find(part).unwrap_or_else(|| panic!("{part} after {at}: {s}")) + part.len();
        }
        assert!(!s.contains('?'), "{s}");
        assert!(text_layer(&[word("ok")], "PCText0").characters.is_empty());
    }

    #[test]
    fn text_layer_is_invisible_text_fitted_to_each_box() {
        let w = PlacedWord { text: "Hi".into(), origin: [10.0, 20.0], across: [30.0, 0.0], up: [0.0, 9.3] };
        let s = String::from_utf8(text_layer(&[w], "F").content).unwrap();
        assert!(s.contains("3 Tr") && s.contains("/PCHelv 1 Tf"), "{s}");
        let width = helvetica_width("Hi", 1.0);
        // "Hi" has no descender: its box spans the cap height, from the baseline up.
        assert!(s.contains(&format!("{} 0 0 {} 10 20 Tm (Hi) Tj", num(30.0 / width), num(9.3 / CAP_HEIGHT))), "{s}");
        assert!(s.starts_with("/OCR BMC") && s.ends_with("EMC\n"));
    }

    /// A word box is tight around the ink, so the text's size and baseline come from the letters:
    /// capitals, lowercase without ascenders, descenders.
    #[test]
    fn the_text_is_as_tall_as_the_scanned_word() {
        assert_eq!(ink_extent("DT"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("402337"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("sun"), (X_HEIGHT, 0.0));
        assert_eq!(ink_extent("gap"), (X_HEIGHT, -DESCENT));
        assert_eq!(ink_extent("Gallus.Ze@camtel.cm"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("Corporation"), (CAP_HEIGHT, -DESCENT));
        assert_eq!(ink_extent("сон"), (X_HEIGHT, 0.0));
        assert_eq!(ink_extent("σαν"), (X_HEIGHT, 0.0));
        assert_eq!(ink_extent("μια"), (X_HEIGHT, -DESCENT));
        assert_eq!(ink_extent("βήμα"), (CAP_HEIGHT, -DESCENT));
        assert_eq!(ink_extent("ΑΘΗΝΑ"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("супа"), (X_HEIGHT, -DESCENT));
        assert_eq!(ink_extent("Дом"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("è"), (CAP_HEIGHT, 0.0));
        assert_eq!(ink_extent("3月"), (SQUARE_TOP, SQUARE_BOTTOM));
        assert_eq!(ink_extent("--"), (BOX_EM - DESCENT, -DESCENT));
        let w = PlacedWord { text: "gap".into(), origin: [0.0, 100.0], across: [20.0, 0.0], up: [0.0, 7.3] };
        let s = String::from_utf8(text_layer(&[w], "F").content).unwrap();
        let em = 7.3 / (X_HEIGHT + DESCENT);
        assert!(s.contains(&format!(" 0 0 {} 0 {} Tm (gap) Tj", num(em), num(100.0 + em * DESCENT))), "{s}");
    }

    /// A column's word runs down the page, over its whole box.
    #[test]
    fn a_word_written_down_runs_down_the_page() {
        let to_user = |x: f32, y: f32| [x as f64, 800.0 - y as f64];
        let w = PlacedWord::place(&Word { text: "縦書き".into(), rect: [100.0, 200.0, 120.0, 260.0], down: true }, to_user);
        assert_eq!((w.origin, w.across, w.up), ([100.0, 600.0], [0.0, -60.0], [20.0, 0.0]));
    }

    #[test]
    fn rotated_pages_keep_the_reading_direction() {
        // A page turned 90°: image x runs up the page.
        let to_user = |x: f32, y: f32| [y as f64, x as f64];
        let w = PlacedWord::place(&Word { text: "Up".into(), rect: [0.0, 0.0, 50.0, 10.0], down: false }, to_user);
        assert_eq!(w.across, [0.0, 50.0]);
        assert_eq!(w.up, [-10.0, 0.0]);
    }

    /// #103: every release package's layout puts the models where the installed app looks.
    /// Mirrors packaging/{windows/package.ps1,macos/package.sh,linux/package.sh,freebsd/package.sh}.
    #[test]
    fn finds_the_models_in_every_release_package_layout() {
        let base = std::env::temp_dir().join(format!("cleonpdf-ocr-layouts-{}", std::process::id()));
        let layouts = [
            ("windows", "CleonPDF", "CleonPDF/models"),
            ("macos", "CleonPDF.app/Contents/MacOS", "CleonPDF.app/Contents/Resources/models"),
            ("linux-deb-rpm", "usr/bin", "usr/share/cleonpdf/models"),
            ("linux-tar", "cleonpdf-1.0.0-linux-x86_64/bin", "cleonpdf-1.0.0-linux-x86_64/share/cleonpdf/models"),
            ("appimage", "CleonPDF.AppDir/usr/bin", "CleonPDF.AppDir/usr/share/cleonpdf/models"),
            ("flatpak", "app/bin", "app/share/cleonpdf/models"),
            ("freebsd", "usr/local/bin", "usr/local/share/cleonpdf/models"),
        ];
        for (name, exe_dir, models_dir) in layouts {
            let root = base.join(name);
            let (exe_dir, models_dir) = (root.join(exe_dir), root.join(models_dir));
            std::fs::create_dir_all(&exe_dir).unwrap();
            std::fs::create_dir_all(&models_dir).unwrap();
            let found = || Models::dirs_beside_exe(&exe_dir).iter().find_map(|d| Models::in_dir(d, Script::Latin));
            assert_eq!(found(), None, "{name}: no models yet");
            let (model, characters) = Script::Latin.files();
            for file in [FINDER_MODEL, model, characters] {
                std::fs::write(models_dir.join(file), b"model").unwrap();
            }
            let models = found().unwrap_or_else(|| panic!("{name}: models in {} not found", models_dir.display()));
            assert_eq!(models.dir.canonicalize().unwrap(), models_dir.canonicalize().unwrap(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The message tells end users what to do; release builds have no cargo.
    #[test]
    fn missing_models_message_is_for_end_users() {
        let message = OcrError::NoModels.to_string();
        assert!(!message.contains("cargo") && message.contains("CLEONPDF_MODELS"), "{message}");
    }

    /// End to end on rendered text, when the models are installed (`cargo xtask models`).
    #[test]
    fn reads_rendered_text() {
        let Some(models) = Models::find(Script::Latin) else {
            eprintln!("skipped: OCR models not installed");
            return;
        };
        let ocr = Ocr::load(&models, "en").unwrap();
        for l in LANGUAGES {
            let ocr = Ocr::find(l.code).unwrap();
            assert!(l.letters_known_to(&ocr.reader), "{}: the model lacks some of its letters", l.name);
        }
        assert!(matches!(Ocr::load(&models, "xx"), Err(OcrError::Language(_))));
        let (w, h, px) = test_image::hello();
        let lines = ocr.recognize(&px, w, h).unwrap();
        let text: Vec<String> = lines.iter().map(Line::text).collect();
        assert!(text.iter().any(|t| t.contains("HELL") && t.contains("WOR")), "{text:?}");
        let word = lines.iter().flat_map(|l| &l.words).find(|w| w.text.contains("HELL")).unwrap();
        assert!(word.rect[0] >= 10.0 && word.rect[0] < 60.0, "{word:?}");
    }

    /// Images of extreme shapes, blank, black or noisy, are read without a crash, and bytes that don't
    /// fit the size are refused.
    #[test]
    fn odd_images_are_read_without_a_crash() {
        let Some(models) = Models::find(Script::Japanese) else {
            eprintln!("skipped: OCR models not installed");
            return;
        };
        let ocr = Ocr::load(&models, "ja").unwrap();
        for (w, h) in [(1u32, 1u32), (1, 4000), (4000, 1), (31, 33), (300, 200)] {
            let noise = |i: u32| (i.wrapping_mul(2_654_435_761) >> 24) as u8;
            for fill in [|_: u32| 255u8, |_| 0, |i| if i % 7 < 3 { 0 } else { 255 }, noise] {
                let px: Vec<u8> = (0..w * h).map(fill).collect();
                let found = ocr.find_lines(&px, w, h).unwrap();
                ocr.turn(&found).unwrap();
                ocr.read(&found).unwrap();
            }
        }
        assert!(matches!(ocr.recognize(&[0; 5], 2, 2), Err(OcrError::EmptyImage)));
        assert!(matches!(ocr.recognize(&[], 0, 0), Err(OcrError::EmptyImage)));
    }

    mod test_image {
        /// "HELLO WORLD" drawn with blocky 5×7 letters, 4 pixels per dot, black on white.
        pub fn hello() -> (u32, u32, Vec<u8>) {
            const GLYPHS: &[(char, [&str; 7])] = &[
                ('H', ["X...X", "X...X", "X...X", "XXXXX", "X...X", "X...X", "X...X"]),
                ('E', ["XXXXX", "X....", "X....", "XXXX.", "X....", "X....", "XXXXX"]),
                ('L', ["X....", "X....", "X....", "X....", "X....", "X....", "XXXXX"]),
                ('O', [".XXX.", "X...X", "X...X", "X...X", "X...X", "X...X", ".XXX."]),
                ('W', ["X...X", "X...X", "X...X", "X.X.X", "X.X.X", "XX.XX", "X...X"]),
                ('R', ["XXXX.", "X...X", "X...X", "XXXX.", "X.X..", "X..X.", "X...X"]),
                ('D', ["XXXX.", "X...X", "X...X", "X...X", "X...X", "X...X", "XXXX."]),
            ];
            let text = "HELLO WORLD";
            let (dot, x0, y0) = (4u32, 40u32, 40u32);
            let (w, h) = (x0 * 2 + text.len() as u32 * 6 * dot, y0 * 2 + 7 * dot);
            let mut px = vec![255u8; (w * h * 4) as usize];
            for (i, c) in text.chars().enumerate() {
                let Some((_, rows)) = GLYPHS.iter().find(|g| g.0 == c) else { continue };
                for (ry, row) in rows.iter().enumerate() {
                    for (rx, b) in row.bytes().enumerate() {
                        if b != b'X' {
                            continue;
                        }
                        for dy in 0..dot {
                            for dx in 0..dot {
                                let x = x0 + (i as u32 * 6 + rx as u32) * dot + dx;
                                let y = y0 + ry as u32 * dot + dy;
                                let o = ((y * w + x) * 4) as usize;
                                px[o..o + 3].copy_from_slice(&[0, 0, 0]);
                            }
                        }
                    }
                }
            }
            (w, h, px)
        }
    }
}
