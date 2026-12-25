//! The languages text is recognized in: which model reads each, and which letters it is written
//! with, so that a doubtful accent is read as one the language has.

/// A language of [`LANGUAGES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    /// ISO 639-1 code; Chinese with the script it is written in (`zh-hans`, `zh-hant`).
    pub code: &'static str,
    /// Its name in the language itself (shown as it is in every interface language).
    pub name: &'static str,
    pub script: Script,
    /// The letters beyond a to z it is written with, in lower case. (Latin letters are never foreign:
    /// names and abbreviations in them turn up in every script.)
    letters: &'static str,
}

/// Which model reads a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Latin,
    Cyrillic,
    Greek,
    Japanese,
    Chinese,
    Korean,
}

impl Script {
    /// Whether pages in it may be written in columns from top to bottom.
    pub(crate) fn has_columns(self) -> bool {
        matches!(self, Script::Japanese | Script::Chinese | Script::Korean)
    }

    /// Whether `c` is a character of the script itself, for the scripts too large to list.
    fn has(self, c: char) -> bool {
        let han = matches!(c, '\u{2E80}'..='\u{2FDF}' | '\u{3005}'..='\u{3007}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}');
        match self {
            Script::Latin | Script::Cyrillic | Script::Greek => false,
            Script::Japanese => {
                han || matches!(c, '\u{3031}'..='\u{3035}' | '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}')
            }
            Script::Chinese => han || matches!(c, '\u{3100}'..='\u{312F}' | '\u{31A0}'..='\u{31BF}'),
            Script::Korean => han || matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7A3}'),
        }
    }

    /// The model that reads it and the list of its characters, as named in ATTRIBUTION.toml.
    pub fn files(self) -> (&'static str, &'static str) {
        match self {
            Script::Latin | Script::Japanese | Script::Chinese => ("ppocrv6-small-rec.onnx", "ppocrv6-small-rec.yml"),
            Script::Cyrillic => ("cyrillic-ppocrv5-mobile-rec.onnx", "cyrillic-ppocrv5-mobile-rec.yml"),
            Script::Greek => ("greek-ppocrv5-mobile-rec.onnx", "greek-ppocrv5-mobile-rec.yml"),
            Script::Korean => ("korean-ppocrv5-mobile-rec.onnx", "korean-ppocrv5-mobile-rec.yml"),
        }
    }
}

const fn latin(code: &'static str, name: &'static str, letters: &'static str) -> Language {
    Language { code, name, script: Script::Latin, letters }
}

const fn cyrillic(code: &'static str, name: &'static str, letters: &'static str) -> Language {
    Language { code, name, script: Script::Cyrillic, letters }
}

/// The languages text can be recognized in: by script, then by name. Each was measured on synthetic scans
/// (docs/file-format-parity.md).
pub const LANGUAGES: &[Language] = &[
    latin("ca", "Català", "àçéèíïóòúü"),
    latin("cs", "Čeština", "áčďéěíňóřšťúůýž"),
    latin("da", "Dansk", "æøåéèêóòô"),
    latin("de", "Deutsch", "äöüß"),
    latin("et", "Eesti", "äõöüšž"),
    latin("en", "English", ""),
    latin("es", "Español", "áéíñóúü"),
    latin("fr", "Français", "àâçéèêëîïôœùûüÿ"),
    latin("hr", "Hrvatski", "čćđšž"),
    latin("it", "Italiano", "àèéìíîòóùú"),
    latin("lv", "Latviešu", "āčēģīķļņšūž"),
    latin("lt", "Lietuvių", "ąčęėįšųūž"),
    latin("hu", "Magyar", "áéíóöőúüű"),
    latin("nl", "Nederlands", "áàâçéèêëíïîóôöúûü"),
    latin("nb", "Norsk bokmål", "æøåéèêóòô"),
    latin("pl", "Polski", "ąćęłńóśźż"),
    latin("pt", "Português", "áâãàçéêíóôõúü"),
    latin("ro", "Română", "ăâîșțşţ"),
    latin("sk", "Slovenčina", "áäčďéíĺľňóôŕšťúýž"),
    latin("sl", "Slovenščina", "čšž"),
    latin("fi", "Suomi", "äöåšž"),
    latin("sv", "Svenska", "åäöé"),
    latin("tr", "Türkçe", "çğıöşüâîû"),
    cyrillic("be", "Беларуская", "абвгдеёжзійклмнопрстуўфхцчшыьэюя"),
    cyrillic("bg", "Български", "абвгдежзийклмнопрстуфхцчшщъьюяѝ"),
    cyrillic("kk", "Қазақша", "аәбвгғдеёжзийкқлмнңоөпрстуұүфхһцчшщъыіьэюя"),
    cyrillic("mk", "Македонски", "абвгдѓежзѕијклљмнњопрстќуфхцчџшѐѝ"),
    cyrillic("ru", "Русский", "абвгдеёжзийклмнопрстуфхцчшщъыьэюя"),
    cyrillic("sr", "Српски", "абвгдђежзијклљмнњопрстћуфхцчџш"),
    cyrillic("uk", "Українська", "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя"),
    // Monotonic Greek, as written since 1982.
    Language {
        code: "el", name: "Ελληνικά", script: Script::Greek, letters: "αάβγδεέζηήθιίϊΐκλμνξοόπρσςτυύϋΰφχψωώ"
    },
    Language { code: "ko", name: "한국어", script: Script::Korean, letters: "" },
    Language { code: "ja", name: "日本語", script: Script::Japanese, letters: "" },
    Language { code: "zh-hans", name: "简体中文", script: Script::Chinese, letters: "" },
    Language { code: "zh-hant", name: "繁體中文", script: Script::Chinese, letters: "" },
];

/// How much less a letter counts that the language is not written with. Small enough to settle
/// a doubt (ő or ö, ģ or ġ), too large to change a letter the model is sure of, so a foreign name
/// keeps its own letters.
const FOREIGN: f32 = 0.05;

impl Language {
    pub fn find(code: &str) -> Option<&'static Language> {
        LANGUAGES.iter().find(|l| l.code == code)
    }

    /// The weight of a character the model can give, for text in this language.
    pub(crate) fn weight(&self, character: &str) -> f32 {
        let foreign = character.chars().any(|c| c.is_alphabetic() && !c.is_ascii() && !matches!(c, 'ª' | 'º' | 'µ') && !self.uses(c));
        if foreign { FOREIGN } else { 1.0 }
    }

    /// Whether a model can give every letter of the language, in both cases.
    #[cfg(test)]
    pub(crate) fn letters_known_to(&self, reader: &crate::reader::Reader) -> bool {
        self.letters.chars().all(|l| {
            let upper: String = l.to_uppercase().collect();
            reader.knows(&l.to_string()) && (upper.chars().count() != 1 || reader.knows(&upper))
        })
    }

    fn uses(&self, c: char) -> bool {
        self.script.has(c) || self.letters.contains(c) || self.letters.chars().any(|l| l.to_uppercase().eq([c])) || (self.code == "tr" && c == 'İ')
    }

    /// A full stop or comma after an ideograph or kana is a full-width one, though it may be read
    /// as the small Western one (unless a letter or figure follows: `第3.5版`, `A,B`).
    fn full_width_stops(&self, word: &str) -> String {
        let mut out = String::with_capacity(word.len());
        let mut before = None;
        let mut chars = word.chars().peekable();
        while let Some(c) = chars.next() {
            let ends = before.is_some_and(|b| self.script.has(b)) && !chars.peek().is_some_and(char::is_ascii_alphanumeric);
            out.push(match c {
                '.' if ends => '。',
                ',' if ends && self.script == Script::Japanese => '、',
                ',' if ends => '，',
                _ => c,
            });
            before = Some(c);
        }
        out
    }

    /// Mend what the models are known to misread in this language: the caron that ď, ť and ľ
    /// carry as an apostrophe read as one, a comma below read as a cedilla or a dot above, and Æ read
    /// as two letters, and Latin letters read in a Greek word.
    pub(crate) fn mend(&self, word: String) -> String {
        if matches!(self.script, Script::Japanese | Script::Chinese) {
            return self.full_width_stops(&word);
        }
        if self.script == Script::Greek {
            return greek_lookalikes(word);
        }
        let pairs: &[(&str, &str)] = match self.code {
            "cs" => &[("d'", "ď"), ("d’", "ď"), ("t'", "ť"), ("t’", "ť"), ("ď'", "ď"), ("ť'", "ť")],
            "sk" => &[
                ("d'", "ď"),
                ("d’", "ď"),
                ("t'", "ť"),
                ("t’", "ť"),
                ("l'", "ľ"),
                ("l’", "ľ"),
                ("L'", "Ľ"),
                ("L’", "Ľ"),
                ("ď'", "ď"),
                ("ť'", "ť"),
                ("ľ'", "ľ"),
            ],
            "ro" => &[("ş", "ș"), ("Ş", "Ș"), ("ţ", "ț"), ("Ţ", "Ț")],
            "lv" => &[("ġ", "ģ"), ("Ġ", "Ģ")],
            // Only before a lower-case letter: AE in capitals may be two letters.
            "da" | "nb" if word.strip_prefix("AE").is_some_and(|r| r.starts_with(char::is_lowercase)) => &[("AE", "Æ")],
            _ => return word,
        };
        pairs.iter().fold(word, |w, (from, to)| if w.contains(from) { w.replace(from, to) } else { w })
    }
}

/// Latin letters drawn like Greek ones, and the Greek letter each stands for.
const LOOKALIKES: &[(char, char)] = &[
    ('A', 'Α'),
    ('B', 'Β'),
    ('E', 'Ε'),
    ('Z', 'Ζ'),
    ('H', 'Η'),
    ('I', 'Ι'),
    ('K', 'Κ'),
    ('M', 'Μ'),
    ('N', 'Ν'),
    ('O', 'Ο'),
    ('P', 'Ρ'),
    ('T', 'Τ'),
    ('X', 'Χ'),
    ('Y', 'Υ'),
    ('a', 'α'),
    ('i', 'ι'),
    ('k', 'κ'),
    ('n', 'η'),
    ('o', 'ο'),
    ('p', 'ρ'),
    ('u', 'υ'),
    ('v', 'ν'),
    ('x', 'χ'),
    ('y', 'γ'),
    ('µ', 'μ'),
];

/// A Greek word with Latin letters in it that look like Greek ones ("ΤΙMΗ", the M Latin) is all
/// Greek: the model can't tell such letters apart, and search would miss the word. A word with no
/// Greek letter (PDF, OK), or with a Latin letter unlike any Greek one, is left as read.
fn greek_lookalikes(word: String) -> String {
    let greek = |c: char| matches!(c, '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}') && c.is_alphabetic();
    let latin = |c: char| c.is_ascii_alphabetic() || c == 'µ';
    let lookalike = |c: char| LOOKALIKES.iter().find(|(l, _)| *l == c).map(|(_, g)| *g);
    if !word.chars().any(greek) || !word.chars().any(latin) || word.chars().any(|c| latin(c) && lookalike(c).is_none()) {
        return word;
    }
    word.chars().map(|c| lookalike(c).unwrap_or(c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_listed_once_and_by_name() {
        for w in LANGUAGES.windows(2).filter(|w| w[0].script == w[1].script && w[0].script != Script::Chinese) {
            let key = |l: &Language| l.name.replace('Č', "C").replace('Қ', "К").to_lowercase();
            assert!(key(&w[0]) < key(&w[1]), "{} {}", w[0].name, w[1].name);
        }
        let mut codes: Vec<_> = LANGUAGES.iter().map(|l| l.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), LANGUAGES.len());
        assert_eq!(Language::find("it").map(|l| l.name), Some("Italiano"));
        assert_eq!(Language::find("xx"), None);
    }

    #[test]
    fn letters_the_language_does_not_have_count_less() {
        let of = |code: &str, c: &str| Language::find(code).unwrap().weight(c);
        for (code, own, foreign) in [
            ("hu", "őŐűÉ", "õŌ"),
            ("lv", "ģĢ", "ġ"),
            ("ro", "țȚ", "ġ"),
            ("tr", "ıİğ", "ì"),
            ("en", "aZ", "é"),
            ("ru", "ёЁыz", "іў"),
            ("uk", "їҐ", "ыё"),
            ("sr", "ђЉ", "щ"),
            ("el", "άΩϊΰς", "ϝя"),
        ] {
            own.chars().for_each(|c| assert_eq!(of(code, &c.to_string()), 1.0, "{code} {c}"));
            foreign.chars().for_each(|c| assert_eq!(of(code, &c.to_string()), FOREIGN, "{code} {c}"));
        }
        for (code, own, foreign) in [("ja", "猫あア々ー漢", "é한"), ("zh-hans", "国说", "あ한"), ("zh-hant", "國說", "ア"), ("ko", "한국韓", "あ")]
        {
            own.chars().for_each(|c| assert_eq!(of(code, &c.to_string()), 1.0, "{code} {c}"));
            foreign.chars().for_each(|c| assert_eq!(of(code, &c.to_string()), FOREIGN, "{code} {c}"));
        }
        // Signs, digits and the ordinals are nobody's letters.
        ["€", "5", "«", "º", " ", ""].iter().for_each(|c| assert_eq!(of("it", c), 1.0, "{c}"));
        assert_eq!(of("it", "猫"), FOREIGN);
    }

    #[test]
    fn known_misreadings_are_mended_only_where_they_belong() {
        let mend = |code: &str, w: &str| Language::find(code).unwrap().mend(w.into());
        assert_eq!(mend("sk", "l'udia"), "ľudia");
        assert_eq!(mend("cs", "žlut'oučký"), "žluťoučký");
        assert_eq!(mend("sk", "dážď'"), "dážď");
        assert_eq!(mend("ro", "Şi ţara"), "Și țara");
        assert_eq!(mend("tr", "şiir"), "şiir");
        assert_eq!(mend("cs", "l'udia"), "l'udia", "Czech has no ľ");
        assert_eq!(mend("zh-hans", "有效期为两年."), "有效期为两年。");
        assert_eq!(mend("zh-hant", "生效,有效1,200.50元"), "生效，有效1,200.50元");
        assert_eq!(mend("ja", "猫,犬.第3.5版"), "猫、犬。第3.5版");
        assert_eq!(mend("nb", "AErlig"), "Ærlig");
        assert_eq!(mend("nb", "AEG"), "AEG");
        assert_eq!(mend("it", "dell'università"), "dell'università");
        assert_eq!(mend("el", "ΤΙMΗ"), "ΤΙΜΗ");
        assert_eq!(mend("el", "EΤΕ."), "ΕΤΕ.");
        assert_eq!(mend("el", "στηv"), "στην");
        assert_eq!(mend("el", "µια"), "μια");
        assert_eq!(mend("el", "PDF"), "PDF", "no Greek letter: a Latin word");
        assert_eq!(mend("el", "Windows-σύστημα"), "Windows-σύστημα", "W and d are like no Greek letter");
        assert_eq!(mend("en", "ΤΙMΗ"), "ΤΙMΗ", "only in Greek");
    }
}
