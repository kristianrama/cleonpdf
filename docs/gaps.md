# Where CleonPDF falls short of Acrobat Pro

> **Last reviewed:** 2026-10-12 · **Last updated:** 2026-10-12 · **Change:** minor (gap 6: #1398 stamps read upright on rotated pages; estimates unchanged) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-12 · **Last updated:** 2026-10-12 · **Change:** minor (gap 6: #1317, #1327, #1302, #1315 and #1340; estimates unchanged) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-12 · **Change:** minor (#1316: replacing a line keeps a neighbouring line whose glyph box overlaps; gap 3 remains) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-12 · **Change:** gap 4 closed: the web build prints through the browser's print dialog; exclusive image-crop resize follow-up; minor (Word invoice regression coverage, #773; Office fidelity still partial; gap 2: hayro patch counts after the native-gradient backport) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-12 · **Change:** minor (gap 13: large-file memory measured, edits keep two copies instead of three, file-backed input blocked on gap 2) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-11 · **Change:** minor (gap 1 closed by #836; fixed issues removed from gaps 3, 6 and 16) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)
> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-11 · **Change:** minor (document-font subset completion and curved/shared image clips in the contributor fork; gap 2: hayro patch counts after the native-gradient backport) · **Target:** Adobe Acrobat Pro (Acrobat DC, continuous track 26.002.21931, macOS)

Every known shortfall, one entry each, ranked by what it costs users. This is the work list: agents
choose from the top unless the owner says otherwise, and prefer these over new P2/P3 checklist
features. The numbers behind it are in [target-app-parity.md](target-app-parity.md); the per-feature
detail is in `parity/acrobat-features.toml` (`cargo xtask parity --partial` lists what each partial
feature lacks).

No gap blocks the [alpha gate](roadmap.md#alpha-gate); gap 8 holds the convert-and-share
workflow's partial sub-cases and is the first beta item. Gap numbers are kept when a gap closes, so
references elsewhere stay valid (gap 1, encrypted output Acrobat rejected, closed with #836; gap 4,
no printing on the web, closed by printing through the browser's print dialog).

Hours are Opus 5.5 agent wall-clock hours. "Doc" names the parity document the gap belongs to.
When a gap closes, delete its entry, note it in the [ROADMAP.md](../ROADMAP.md) progress log and
update the numbers.

## Summary

| # | Gap | Kind | Hours | Doc |
|---|---|---|---|---|
| 2 | Rendering is borrowed and its fidelity unmeasured | feature, spec | 110–190 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 3 | Editing existing text is fragile on real files | feature | 100–180 | [target-app-parity.md](target-app-parity.md) |
| 5 | Chinese UI: a catalog-sized Chinese face on the web, a Kai face on desktop | localization | 3–6 | [localization-parity.md](localization-parity.md) |
| 6 | Open-issue backlog of wrong results in shipped features | stability | 45–80 | this file |
| 7 | OCR reads only unaccented Latin | feature | 40–75 | [file-format-parity.md](file-format-parity.md) |
| 8 | Office export weak, Office import absent | file format | 55–100 | [file-format-parity.md](file-format-parity.md) |
| 9 | No Preflight; PDF/A partial; PDF/X and PDF/UA absent | standards | 65–115 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 10 | Signatures: no real-card check, no document timestamp tool, no appearances | feature, hardware | 40–70 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 11 | Accessibility: checker only, no tagging tools | feature | 40–70 | [target-app-parity.md](target-app-parity.md) |
| 12 | No measured fidelity harness against Acrobat | quality | (in 2) | [target-app-parity.md](target-app-parity.md) |
| 13 | Performance budgets and lazy loading of very large files | performance | 25–45 | this file |
| 14 | Arabic not mirrored; no Hindi, Indonesian, Korean, Vietnamese | localization | 30–50 | [localization-parity.md](localization-parity.md) |
| 15 | Forms: JavaScript object model, actions, submit, XFA depth | feature | 40–75 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 16 | UI precision gaps (multi-select move, rulers, accelerators, windows) | UI/UX | 30–60 | [ui-parity.md](ui-parity.md) |
| 17 | Certificate security and other protect gaps | feature, spec | 15–30 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 18 | Print production tools absent | feature | 25–45 | [target-app-parity.md](target-app-parity.md) |
| 19 | Preferences mostly missing | UI/UX | 15–25 | [ui-parity.md](ui-parity.md) |
| 20 | Scanners, GPU page rendering, pen pressure, Read Out Loud | hardware | 25–50 | [hardware-parity.md](hardware-parity.md) |
| 21 | Compare: no side-by-side view or filters | feature | 10–20 | [target-app-parity.md](target-app-parity.md) |
| 22 | PDF 2.0 extras, linearization, Arlington validation | spec | 20–35 | [pdf-spec-parity.md](pdf-spec-parity.md) |
| 23 | Local AI provider (summarize, ask, alt text, redaction suggestions) | AI | 20–40 | [target-app-parity.md](target-app-parity.md) |
| 24 | Checklist not diffed against Acrobat's own menus | measurement | 4–8 | [target-app-parity.md](target-app-parity.md) |

## The gaps

### 2. Rendering is borrowed and its fidelity unmeasured

- **Missing:** our own renderer (M2: `model` crate, font engine, DisplayList devices, ADR-0004), or
  an owner decision to adopt another engine; and any measurement of rendering against Acrobat.
- **Evidence:** pages are drawn by vendored `hayro` 0.7 with 26 local patches to `hayro-interpret`,
  15 to `hayro`, 3 to `hayro-jbig2` and 17 to `hayro-syntax` (`vendor/README.md`); `lopdf` still
  backs document inspection. All 7 rendering P0 features are `partial`. User reports: TikZ pattern
  fills drawn wrong ([#794](https://github.com/storytold/pdfcraft/issues/794)), blurry text at
  1080p/1440p ([#730](https://github.com/storytold/pdfcraft/issues/730)), fixed zoom sizes differ
  from Acrobat ([#739](https://github.com/storytold/pdfcraft/issues/739)). An outside author
  proposes his MIT/Apache renderer as the bridge
  ([#841](https://github.com/storytold/pdfcraft/issues/841)).
- **Impact:** every page a user sees. Wrong glyphs, shadings or blend modes erode trust faster than
  any missing feature.
- **Fix:** first a fidelity harness (gap 12), then the renderer: own devices (150–250 h in the old
  plan) or an adopted engine plus our own font and text layers.
- **Estimate:** 110–190 h (includes the harness). **Owner decision needed** on #841 vs M2.
  **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 3. Editing existing text is fragile on real files

- **Fork progress (2026-10-11):** compatible words and subset-font spaces form lines;
  source fonts lacking a space glyph remain reusable; inline editing previews remove source
  glyphs on a clone. Aligned visual rows now form mixed-style regions (including matrix-scaled headings),
  with source-run styles preserved during editing and delete/save/reopen regressions. A private
  real-file acceptance check and opt-in UI regression supplement synthetic coverage.
  Embedded sfnt faces now render in the editor, including Mac format-6 subsets adapted in memory
  through the PDF Unicode map. Source baselines remain stable; draft frames expand/shrink with
  visible text, and `text_edit_layout` measures saved draft bounds without applying them.
  Page/path-clipped artwork bounds and text-first hit testing prevent large cropped images from
  blocking text. A separate private four-page regression opens all 73 detected text regions;
  curve/hole hit testing now evaluates clipping paths and fill rules. A clip the image owns
  moves with it across nested states and content streams; shared path clips stay where they are.
  Full matching document fonts complete absent subset glyphs; explicit installed/file font
  selection, TrueType/OpenType-CFF embedding, disjoint style ranges, marked paragraph boundaries
  and single-face OpenType shaping/bidi have regression coverage. Actual Chinese keyboard
  insertion/deletion and save/reopen renders are checked on all four private pages.
  Legacy non-SFNT previews, mixed-font/style contextual runs, structure-tree fidelity and reliable
  semantic grouping on every untagged PDF remain open. Replacing one line or paragraph no longer
  removes a distinct neighbour whose glyph box overlaps (#1316); a second drawing on the same
  baseline is still replaced. Estimates are unchanged.

- **Measured on real files (2026-10-29, local only, never committed):** two lecture-note PDFs made
  by LaTeX and saved through macOS Quartz (74 and 68 pages, Computer Modern CFF subsets, no
  structure tags). Replacing a line with letters the subset has keeps the font, size and place
  (checked in Poppler). Found, in the order they matter:
  - **Fixed:** a word space written as `Tc` (Quartz justification) was lost in the editor's line
    text (`o di questi` read `odiquesti`); the search path already handled it.
  - **Mostly fixed:** one printed line was split into several editor lines where Quartz starts a
    new text object mid-word (`s` + `econda`); each fragment was its own paragraph, and rewriting
    that "paragraph" redrew the text in a 35 pt column over the page. The cause was the join test
    asking for exactly equal `Tc`, while Quartz gives every object of a line its own `Tc` a few
    thousandths of an em apart; spacing is now compared as a distance on the page (2% of the
    glyph size). Same-font, same-size splits at a seam fell from 136 to 38 and 187 to 47 in the
    two files. The last word of a justified line, whose `Tc` is a
    word-space-sized 0.38 em (cancelled inside its letters) against 0 for the rest of the line, now
    joins it too, so "ciascun" + "o di questi" is one line (49 and 55 fewer editor lines in the two
    files). A row a rewrite adds beyond the source's rows (a longer paragraph wraps
    to one more line) now takes the left edge and width of the last source row, so it keeps the
    hanging indent instead of starting under the "iii)" label (2026-10-30, seen failing first).
    Rows a wrap produced are now soft: the editor text keeps a real `\n` only where the source
    breaks a line by choice, so deleting words pulls the following rows up instead of leaving the
    old line breaks standing (2026-10-30; a row boundary counts as soft when the next row's first
    word would not have fitted in the space left, and only for upright, same-size, left-aligned
    paragraphs of at least 16 characters per row where most boundaries agree). Each rule was
    switched off in turn and its test failed. **Still open:** the added rows are not reflowed into
    the space below the paragraph; reflow stops at a row ending in a hyphen; centred titles, poems
    and ragged short rows keep their hard breaks; the heuristic is a guess by nature (a line
    that happens to end where the wrap would have is read as soft); the live preview in the editor
    keeps the old rows until the edit is applied.
    Checked on synthetic PDFs from Chromium, LibreOffice, reportlab and wkhtmltopdf (2026-10-31):
    the reflow works on all four. A browser PDF whose subset font holds only the glyphs the text
    used (a "fi" ligature and no loose "f") had its row measured with the word missing, so a
    rewritten heading came out 32% wider; a row's width is now measured with the ligature, and left
    uncalibrated when a word can't be measured. **Fixed (2026-12-29):** a word with such an "f"
    was still drawn with the "f" in Helvetica (a whole line in Helvetica when one line was
    replaced); an f, ff, fi, fl, ffi or ffl the subset keeps only as a ligature glyph is now
    written with that glyph in the source font, found by its presentation form (Chromium) or by
    its letters (pdfTeX, Word), with ActualText for the letters when the glyph reads as U+FB01,
    and a rewrapped row measures it as drawn. Synthetic subsets only; not checked on a real
    browser PDF. **Still open from that check:** a loose letter the subset has in no glyph (an
    "f" before a letter it has no ligature with, "st" and other ligatures) is drawn in a
    substitute face; a browser PDF whose paragraphs are 10 pt apart
    reads as one block (a deliberate mixed-style region, see above).
    **Fixed:** wkhtmltopdf's word-by-word text read back with tabs between words, because its
    font maps the space glyph to U+0009 in ToUnicode. A ToUnicode entry that is a single tab,
    line feed, carriage return, vertical tab or form feed now reads as a space, and a space is
    written with that glyph (`cleonpdf-fonts`); the sample's paragraphs round-trip pixel for
    pixel and a retyped paragraph wraps and justifies with real spaces.
    **Fixed:** row baselines followed the row's index, so a paragraph of such a block that lost a
    row moved the 10 pt gap into the middle of the next paragraph (and one that gained a row
    pushed the next one's gap the wrong way). Rows now sit on the source row at the same place in
    the same paragraph (a group of rows between hard breaks), and each baseline is the one above
    minus the step between those source rows, so the gap stays between the paragraphs. Seen on a
    Chromium page. A paragraph that grows still does not move the blocks around it (Acrobat's
    text boxes don't either); the layout and the edit's result now say which paragraphs it ends
    up drawn over (`covers`, 1-based in the tools), and the inline editor tints them and turns
    its frame amber. Not done: a warning when the apply happens without the editor (a tool call
    only reports it), and an option to push the blocks below down.
    **Fixed:** the italic words of a LaTeX paragraph (`due.pdf`) read back with a space between
    every letter and overprinted when the paragraph was edited. Their runs set a negative `Tc`
    (about −0.47 em) and the `TJ` numbers inside the words (about −472) give it back; the reader
    counted each number as a gap, and the rewrite repeated the `Tc` on every glyph. A gap is now
    what is left after the glyph's own `Tc`, and a run whose negative `Tc` is given back is
    rewritten with that word gap and no `Tc`. The block rewrite also keeps the source's own word
    gap under any justification slack. Seen on LaTeX/Quartz italics only.
    A paragraph the source justified (most rows but the last end at one right edge) is now
    justified again when it is rewrapped, with its own word spaces instead of the ones of the rows
    it replaces: the slack goes to the spaces as TJ adjustments (word spacing does nothing in a
    composite font), up to one em per space, and the stretch of letters that kept row widths in
    browser PDFs is dropped. A ragged paragraph, a hard-broken row and the last row stay as they
    were. Checked on the same four files: Chromium and reportlab come out flush; `due.pdf` looks
    the same. Rows are only justified at spaces the font can show as such: a word-by-word PDF with
    tabs still gets uneven gaps.
  - **By design, not a defect:** a heading (17 pt bold) and the paragraph after it come out as one
    paragraph. That is the mixed-style region a contributor added on 2026-10-11 (rows keep their own
    style on a rewrite; `mixed_styles_and_matrix_sizes_form_visual_regions_without_merging_columns`
    and four more tests fix it). Acrobat boxes them apart. Splitting them was tried on 2026-10-29
    (a lone line over 15% larger than the next, with a line of room below) and broke those five
    tests, so it is a product decision: either regions stay, or a heading becomes its own paragraph.
  - **Fixed for reading and search:** an accent drawn as its own glyph (TeX builds è from a grave
    accent and an e laid over it) read as a grave accent then `e` in the editor and in search, so
    "perché" was not found (41 and 39 times in the two files). A spacing accent whose advance
    overlaps the next letter is now one accented letter in the editor's line text
    (`cleonpdf_fonts::compose_accent`, 1043 and 1081 bare accents fell to 7 and 5) and in the
    search glyphs (`perché` now finds 41 and 39). **Still open:** the few accents whose letter
    falls on the next line, and writing one back: an edited paragraph shows each accented letter
    as a single glyph from the fallback face (heavier than the subset's), because the subset has
    no `è`; it could be drawn as accent, kern and letter in the source font instead.
  - **Fixed:** editing a paragraph that holds ligatures and an italic run broke
    its second row (after changing "Un" to "Ogni", the row came out letter-spaced and one word
    wrapped onto a line of its own). Four causes found on 2026-10-29, all about justification, which
    Quartz writes as a word-space `Tc` that `TJ` numbers cancel inside the words. (1) A run that
    ended with such a gap lost it before the next run, so the paragraph read "eﬀettolimitato"
    (`TextLine::gap_after`; 185 and 124 paragraphs in the two files regain a space). (2) The
    rewrite repeated that `Tc` on every glyph (`TextState::without_justification`, with `Tc`/`Tw`
    set around a one-line replacement). (3) The rewrite added a space's advance to a gap that was
    already the whole gap (`TextState::space_advance`). (4) The calibration of a run's measured
    width counted the gap after its last glyph, inflating the run by about 16% and wrapping the
    row. The edited row now matches the original. The `è` the subset lacks is
    now drawn the way TeX draws it, from the font's own grave accent and `e` laid over each other
    (`word_pieces`: forward to centre the accent, the accent, back, the letter; the accent adds
    no advance), so an edited line stays in the document's face. **Still open:** a letter built
    this way ignores the italic slant of the accent, and a font that has no spacing accent
    glyph (an accent never used in the file) still falls back to Helvetica.

- **Missing:** robust in-place editing of text CleonPDF didn't write: subset fonts without the
  needed glyphs, CJK and right-to-left text, rotated text edited turned in place, lists, superscript/subscript, keeping
  structure tags, find and replace in edit mode; vector and object editing; arrange and align.
- **Evidence:** `edit.text-edit` is partial (font reused or Helvetica substituted); `edit.keep-tags-on-edit` is partial
  (marked content survives every kind of text edit on a synthetic tagged page, not yet checked on real files);
  `edit.rotated-text-editing` is shipped (turned text joins, groups and rewraps along its
  baseline, keeps its angle and is edited turned in place; vertical WMode 1 text is read, edited and written
  back in columns under `edit.rtl-cjk-editing`, its columns broken by the Japanese kinsoku rules,
  push-out only, and horizontal Chinese and Japanese lines break between characters by the same
  rules (0.4.5); no hanging punctuation);
  `edit.rtl-cjk-editing`, `edit.vector-edit`, `edit.edit-object-tool` are planned. Users:
  [#766](https://github.com/storytold/pdfcraft/issues/766) (editing Arabic text),
  [#844](https://github.com/storytold/pdfcraft/issues/844) (several elements now move together on
  one page, not across pages),
  [#787](https://github.com/storytold/pdfcraft/issues/787) (move images between pages),
  [#791](https://github.com/storytold/pdfcraft/issues/791).
- **Impact:** "Edit PDF" is one of Acrobat Pro's top reasons to buy. Substituting Helvetica changes
  how a document looks.
- **Estimate:** 100–180 h (the longest feature pole, M7). **Doc:** [target-app-parity.md](target-app-parity.md).

### 5. Chinese UI: a catalog-sized Chinese face on the web, a Kai face on desktop

- **Done (2026-10-28, ships in the next release):** native builds embed LXGW WenKai Lite (OFL-1.1,
  from craft-fonts' opt-in `simplified-chinese-manifest.txt`; `AGENTS.md` §1.1 still bars Noto CJK).
  With it the embedded fonts alone draw every Han character of the Simplified catalog in every
  interface family (a test asserts it) and every one of the 788 in the Traditional catalog (reported,
  not asserted). An installed Chinese system face (YaHei, PingFang, …) still goes first, so the
  interface keeps a sans design where one exists. The release and CI pin of craft-fonts moved to a
  revision that holds the face; the old pin had neither it nor the Hebrew and Devanagari faces.
- **Missing:**
  - the web build's Chinese face is a subset: `build.rs` cuts LXGW WenKai Lite to the 1,159
    characters of the two Chinese catalogs (`crates/fonts/web-chinese-chars.txt`, about 0.5 MB
    instead of 13 MiB; a test in `ui-egui` fails when a catalog gains a character the list lacks).
    The face's licence reserves its names but allows a subset made solely for web delivery that is
    not offered as an installable font, and this one exists only as bytes inside the wasm. **The
    owner should confirm that reading.** Text outside the catalogs (file names, document titles in
    Chinese) still shows boxes on the web, and it was checked here only by tests and by building
    the font table natively, not in a browser;
  - on a machine with no Chinese system font, the UI draws Chinese in a Kai (handwriting) design,
    for Traditional too, where shared characters take Simplified forms;
  - a sans Hans face in craft-fonts would replace it;
  - not yet seen in a built release, only in tests.
- **Evidence:** [#826](https://github.com/storytold/pdfcraft/issues/826),
  [#688](https://github.com/storytold/pdfcraft/issues/688),
  [#728](https://github.com/storytold/pdfcraft/issues/728),
  [#758](https://github.com/storytold/pdfcraft/issues/758),
  [#689](https://github.com/storytold/pdfcraft/issues/689) (Flatpak).
- **Impact:** the second-largest language group saw a broken interface on the web build only,
  although the catalog is 97% translated; the interface text now has glyphs there too (not yet seen in a browser).
- **Estimate:** 3–6 h (web subset and a sans Hans face). **Doc:**
  [localization-parity.md](localization-parity.md).

### 6. Open-issue backlog of wrong results in shipped features

- **Missing:** fixes for the ≈ 13 of ≈ 25 filed reports of features marked `shipped` that give wrong results still open,
  plus triage of ≈ 220 other open issues.
- **Evidence:** 245 open issues on 2026-10-10. The first batch of `fix(...)` reports was fixed by
  2026-10-10 (#799, #800, #807, #809, #810, #811, #815, #816, #817, #818, #819, #821). Stamps placed
  on a rotated page read upright: rubber stamps, natural-size and explicit-rectangle images, and
  PDF-page stamps (#1398). A later
  batch keeps a cloudy comment flatten cannot draw (#1317), leaves a refused text-box restyle or
  resize unchanged (#1327), keeps arrow defaults off plain lines (#1302), stops a custom text
  match on the separator instead of the next glyph (#1315), and states the vertical-text
  redaction refusal without claiming an overlap (#1340). The rest of the backlog is untriaged.
- **Impact:** every one is a user who lost trust. Crash reports outrank feature work
  (`AGENTS.md` §4).
- **Estimate:** 45–80 h (≈ 0.2–0.4 h per issue). **Doc:** this file.

### 7. OCR lacks Arabic, Hebrew, Thai and Indic scripts, and clean-up

- **Missing:** Arabic, Hebrew, Thai and Indic scripts; several languages on one page;
  editable-text output; straightening
  the page image itself (a slanted page is straightened for reading only, 2026-12-22; a sideways
  or upside-down one is read and rotated upright, 2026-12-23), despeckle, background and camera
  clean-up; MRC compression; pluggable engines; OCR in the browser; scanner input.
- **Evidence:** `ocr.ocr-languages` partial (23 languages in the Latin alphabet, 7 in Cyrillic, Japanese, Chinese and Korean since 2026-12-24, Greek since 2026-12-25,
  Dutch of [#744](https://github.com/storytold/pdfcraft/issues/744) included). Acrobat ships on-device recognition for dozens of languages.
- **Impact:** scanned documents are a core Pro workflow outside English.
- **Estimate:** 20–45 h. PaddleOCR publishes openly licensed models (Apache-2.0) for
  Arabic, Thai and Indic scripts. **Doc:**
  [file-format-parity.md](file-format-parity.md).

### 8. Office export weak, Office import absent

- **Missing:** vector rules (lines, borders, filled boxes) and multi-column pages in the Word
  export, which keeps paragraph layout since 2026-12-29 (margins, spacing, line pitch, alignment,
  font family; measured in `word_export_keeps_where_the_text_is`) and justifies justified
  paragraphs of three rows or more since 2027-01-01 (`word_export_keeps_a_justified_paragraph_flush`;
  two-row paragraphs, positioned pages, HTML and RTF stay left-aligned); Excel and PowerPoint export; creating PDFs from HTML,
  web pages and PostScript; SVG/XML/EPS/PS/JPEG 2000 export. Creating PDFs from Office documents
  works since 2026-12-29 through LibreOffice when it is installed (`create.from-office`): not
  bundled, not on the web, not yet in the app's Combine and Create Multiple dialogs.
- **Evidence:** `create.export-docx` partial; the synthetic invoice regression for
  [#773](https://github.com/storytold/pdfcraft/issues/773) now covers absent inferred borders,
  floating watermark text and per-page section sizes. Exact font matching, vector rules and
  broader layout fidelity remain incomplete;
  `create.export-xlsx`, `create.export-pptx`, `create.from-html` planned.
- **Impact:** "Export PDF" and "Create PDF" are two of Acrobat's most used tools.
- **Gate:** lossy or missing sub-cases of the convert-and-share workflow (partial, not blocking).
  First beta items: Create PDF from Office (LibreOffice sidecar, done 2026-12-29) and a Word export
  that keeps layout (paragraph layout done 2026-12-29, justified text 2027-01-01; vector rules and columns left). Both are the scope of 0.6.0, chosen by the owner on 2026-12-29.
- **Estimate:** 55–100 h. **Doc:** [file-format-parity.md](file-format-parity.md).

### 9. No Preflight; PDF/A partial; PDF/X and PDF/UA absent

- **Missing:** Preflight (profiles, single checks and fixups, results tree, reports, droplets);
  PDF/A-1, PDF/A-4 and conformance levels a/u; PDF/X verify and convert; PDF/UA-1/2 verify; PDF/E,
  PDF/VT; output-intent choice; transparency flattening.
- **Evidence:** 12 Preflight features and 9 standards features planned; `optimize.pdfa-validate`,
  `optimize.pdfa-convert` partial (2b/3b structural rules; CMYK documents get no output intent).
  Acrobat ships hundreds of built-in Preflight profiles.
- **Impact:** blocks print shops, archives and accessibility compliance work.
- **Estimate:** 65–115 h. **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 10. Signatures: no real-card check, no document timestamp tool, no appearances

- **Done so far:** `cleonpdf-net` asks an RFC 3161 server the caller names (sign_document
  `timestamp_url` and a Timestamp server field in the Sign dialog, PAdES B-T); nothing is
  requested unless one is given. `sign_add_validation_info` fetches OCSP responses and CRLs for
  the signers' chains and embeds them (PAdES B-LT), refusing non-public hosts unless told otherwise, for the timestamp authority's chain too, and completing a chain from the caIssuers address. The Signatures panel has an Add validation
  information button for it (desktop).
- **Missing:** a check of PKCS #11 tokens and smart cards on real cards (the Sign dialog lists them, asks for the PIN and signs, and `sign_document` takes `pkcs11:…`; all tested against SoftHSM only; by the owner's 2026-11-21 decision this software check is enough for 0.3.0, and a real card is not a 0.3.0 requirement), RSA-PSS and keypad readers; setting a field's own lock in Prepare Form and showing what a signature locked in the Signatures panel (signing with a lock and validating it work, in the Sign dialog and headless); the OS trust store on Linux/Windows/macOS is read but not compared with Acrobat's Windows Integration (no purpose or trust-setting filtering of roots); EU
  Trusted Lists (the interface and the cache are there, checked once against the real lists; no built-in anchors, no comparison with Acrobat); signature graphics and saved appearances; compare signed version; signing in the
  browser.
- **Evidence:** `sign.eutl` partial (`sign_eutl` and Preferences ▸ Signatures: the lists are verified, cached and trusted while granted; no built-in anchors yet); `sign.os-trust`, `sign.field-mdp`, `sign.pkcs11`, `sign.pades-bt`, `sign.ltv`, `sign.ocsp-crl` partial. Checked against real servers for 0.2.4
  (2026-11-12): DigiCert and freeTSA timestamps, the live EU lists, and validation information
  for a real ArubaPEC signature; the eight faults this found are fixed (#79–#86). Users ask for Acrobat-like validation
  ([#824](https://github.com/storytold/pdfcraft/issues/824),
  [#775](https://github.com/storytold/pdfcraft/issues/775),
  [#718](https://github.com/storytold/pdfcraft/issues/718)).
- **Impact:** government and legal users sign with tokens and need B-LT/B-LTA.
- **Estimate:** 40–70 h; tokens need hardware to test. **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 11. Accessibility: only text-only automatic structure creation

- **Missing:** auto-tag mixed text, images, tables, lists, links and fields; connect preview heading
  proposals to Apply; visual Order and Content panels, Reading Order tool, table editor, Make Accessible action,
  Read Out Loud; full keyboard operation of CleonPDF itself and a screen-reader audit.
- **Evidence:** all 32 checker rules, figure alt text, tag property and sibling order edits, and
  a bounded auto-tag preview exist. Apply writes valid structure and parent-tree links for
  text-only files; it refuses mixed content and existing tags;
  `a11y.keyboard-only` (P0) planned, `a11y.app-screen-reader` partial.
- **Impact:** most untagged files still need another editor to build their structure; CleonPDF itself is
  not yet usable without a mouse.
- **Estimate:** 40–70 h. **Doc:** [target-app-parity.md](target-app-parity.md).

### 12. No measured fidelity harness against Acrobat

- **Missing:** side-by-side comparison of rendering, text extraction, form calculation and
  signature validation against Acrobat on synthetic fixtures; pdf.js as an interop oracle (driving
  it needs handwritten JavaScript, which the build does not allow); outputs of real-world inputs
  (embedded subset fonts, CJK, other tools' forms).
- **Evidence:** text extraction has an oracle (word-F1 0.98 against `pdftotext`). Since
  2026-10-26 `cargo xtask interop` (in CI) opens 50 kinds of output in qpdf, Poppler, MuPDF and
  Ghostscript and checks opening, passwords, page counts, text, field values, bookmarks and
  signatures; it found nothing another reader rejects. A by-hand look at page 1 of 18 of them in
  all four renderers found no difference beyond font substitution, and one of our renderer's
  (gap 2): an image filling a page that isn't a whole number of pixels wide gets a light, partly
  covered last column, where Poppler and MuPDF snap the image to the pixel grid.
  Acrobat captures must stay local in `plan/acrobat/` (clean-room, `AGENTS.md` §1.1).
- **Impact:** until it exists, every quality number here is a judgement.
- **Estimate:** counted in gap 2 (≈ 20–30 h of it). **Doc:** [target-app-parity.md](target-app-parity.md).

### 13. Performance budgets and lazy loading of very large files

- **Missing:** `misc.performance-budgets` (P0) and `core.lazy-loading` (P0): open GB files within a
  memory budget, with budgets checked on Tier-1 platforms.
- **Evidence:** #307 brought a 9,156-page file from > 10 GiB to ≈ 500 MiB inspection, but
  file-backed input and global memory budgets remain open; blurry fonts at common resolutions
  (#730). Measured 2026-10-12 on synthetic files (release build, Linux): a 1 GiB file opens at
  1.0 GiB peak in 0.7 s, so viewing holds the whole file once; after edits it held two copies and
  peaked at three (3.1 GiB after five edits), because the previous working file stayed alive while
  the next was written. Edits now let go of it first: five edits peak at 2.1 GiB (8.5 s, was 16 s).
  Saving peaked at three copies and left one more in memory for each save, in the undo history;
  since 2026-12-25 it peaks at two, however many saves (measured on a 480 MB file: one save 1.46 → 0.99
  GiB, four 2.86 → 0.99). A save after an edit writes the working file itself,
  only its new end where the disk clones files (APFS, Btrfs, XFS: 1 KB written instead of 503 MB),
  and files from 16 MB are saved in the background. Since 2026-12-26 a file from 16 MB is held once
  while it is edited too: the working file is written after the file in the file's own buffer, which
  the undo history shares (measured on a 480 MB file, release build, Linux: five edits, a save and an
  edit after it stay at 491 MiB resident and peak, where they took 971; an undo back past the save
  1451 → 971). Still two copies: an undo back past a save (the states after it keep the saved file,
  and the working file is a copy), an edit while something else holds the working file (a page
  clipboard, a recovery snapshot being written, a render that doesn't stop within 250 ms), a file
  that must be written whole (repaired, encryption changed, redacted), signing, the web build, and
  display appearances for comments without one. A 100,000-page file (28 MB)
  opens at 403 MiB in 5.5 s and each edit re-inspects it for ≈ 5 s.
- **Blocked part:** reading a GB file from disk on demand (`ByteSource`) needs every reader to
  take ranges, but the `hayro` renderer parses one contiguous buffer (`Pdf::new(PdfData)`), so it
  waits on gap 2's renderer decision. Until then the budget is one copy of the file to view and to
  edit, two where the cases above still copy.
- **Estimate:** 25–45 h. **Doc:** this file.

### 14. Arabic not mirrored; no Hindi, Indonesian, Korean, Vietnamese

- **Missing:** a right-to-left layout (panels, menus, alignment), bidirectional text in the text
  layout itself (wrapping, typed text); catalogs for Hindi, Indonesian, Korean and Vietnamese
  (Acrobat ships Korean; it ships Arabic in its Middle East edition; it ships none of the other
  three).
- **Evidence:** [localization.md](localization.md) §Arabic; `misc.rtl-ui` planned.
- **Estimate:** 30–50 h (Arabic RTL 20–35, four catalogs 10–15 plus review). **Doc:**
  [localization-parity.md](localization-parity.md).

### 15. Forms: JavaScript object model, actions, submit, XFA depth

- **Missing:** the wider Acrobat JavaScript object model (annotations, layers, dialogs), document
  actions, the Actions tab triggers that run JavaScript, form submission, the debugger, barcode
  fields, rich-text values; XFA flattening and complete dynamic-form fidelity.
- **Evidence:** `form.js-host` partial, `form.document-actions`, `form.submit-form`,
  `edit.action-javascript`, `form.js-debugger`, `form.xfa-flatten` planned; XFA layout, FormCalc
  and data partial.
- **Estimate:** 40–75 h. **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 16. UI precision gaps

- **Missing:** moving several selected objects across pages (same-page moves shipped, #844), single-key tool accelerators,
  rulers, grids and guides, loupe and dynamic zoom, multiple windows and split view, comment
  pop-ups that can be moved, connector lines, customisable quick tools; shortcut display and tool-mode bugs (#746, #721), macOS window controls
  (#789).
- **Estimate:** 30–60 h. **Doc:** [ui-parity.md](ui-parity.md).

### 17. Certificate security and other protect gaps

- **Missing:** encrypting for certificate recipients (and opening such files), security policies,
  attachment-only encryption, redaction pattern locales and partial-word redaction, folder
  redaction, protected view, URL and attachment trust.
- **Estimate:** 15–30 h. **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 18. Print production tools absent

- **Missing:** Output Preview, separations, total area coverage, overprint preview, ink manager,
  colour conversion, printer marks, fix hairlines, flattener preview, colour management settings;
  print as image; PostScript output.
- **Evidence:** 18 print-production features planned (L area).
- **Estimate:** 25–45 h (part of the L area's 30–55). **Doc:** [target-app-parity.md](target-app-parity.md).

### 19. Preferences mostly missing

- **Missing:** most of Acrobat's twenty or so preference pages (General, Documents, Commenting, Forms, Identity,
  Signatures, Security, Measuring, Units and guides, Convert, …). Today: Interface language,
  Documents and view, Identity, Fill & Sign, JavaScript.
- **Estimate:** 15–25 h. **Doc:** [ui-parity.md](ui-parity.md).

### 20. Scanners, GPU page rendering, pen pressure, Read Out Loud

- **Missing:** TWAIN/WIA/ICA/SANE scanning; GPU-accelerated page rendering (pages are rasterized on
  the CPU and uploaded); pressure-sensitive ink; platform text-to-speech.
- **Estimate:** 25–50 h; scanners need hardware. **Doc:** [hardware-parity.md](hardware-parity.md).

### 21. Compare: no side-by-side view or filters

- **Missing:** synchronised side-by-side view, filters by change type, page ranges, scanned
  documents.
- **Estimate:** 10–20 h. **Doc:** [target-app-parity.md](target-app-parity.md).

### 22. PDF 2.0 extras, linearization, Arlington validation

- **Missing:** UTF-8 text strings, associated files (`/AF`), document parts, structure namespaces;
  linearized save (Fast Web View); deterministic save; structural validation against the Arlington
  model.
- **Estimate:** 20–35 h. **Doc:** [pdf-spec-parity.md](pdf-spec-parity.md).

### 23. Local AI provider

- **Missing:** the opt-in provider interface (local model or the user's own endpoint) and the
  features on it: summarize, ask with page citations, alternate-text and redaction suggestions.
  Acrobat's AI Assistant is a cloud service and out of scope.
- **Estimate:** 20–40 h. **Doc:** [target-app-parity.md](target-app-parity.md).

### 24. Checklist not diffed against Acrobat's own menus

- **Missing:** a menu and tool listing captured from Acrobat (names only, `plan/acrobat/`, never
  committed) diffed against the checklist, so that features the checklist never listed show up.
  Also correct `misc.localization` and `misc.installers`, which are still `planned` though both
  ship.
- **Estimate:** 4–8 h. **Doc:** [target-app-parity.md](target-app-parity.md).

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-10-29 | minor | Gap 3: measured on two real LaTeX/Quartz PDFs; word spaces made of `Tc` fixed in the editor's line text; four findings listed as open; estimates unchanged |
| 2026-10-29 | minor | Gap 3: `edit.keep-tags-on-edit` planned → partial, measured (marked content and the structure tree survive each way of editing text on a synthetic tagged page); estimates unchanged |
| 2026-10-28 | minor | Gap 5: native builds embed a Simplified Chinese face (LXGW WenKai Lite) and draw the whole Simplified catalog; the web build and a sans face remain; 6–12 → 3–6 h |
| 2026-10-26 | minor | Gap 12: the interop suite exists (`cargo xtask interop`, 50 cases, four readers, in CI); pdf.js, Acrobat and real-world inputs remain |
| 2026-10-12 | minor | Gap 6: rubber stamps, explicit image rectangles and PDF-page stamps read upright on rotated pages (#1398). Estimates unchanged. |
| 2026-10-12 | minor | #1316: replacing a line or paragraph keeps a neighbouring line whose glyph box overlaps. Gap 3 remains. Estimates unchanged. |
| 2026-10-12 | minor | Exclusive image crops resize with their pixels across nested states, intervening operators and content streams; shared clips remain fixed. Synthetic engine/tool regressions and private image save/reopen checks; estimates unchanged. |
| 2026-10-12 | minor | Gap 13: measured large-file memory; edits no longer keep the previous working file while writing the next (peak 3 → 2 copies); file-backed input recorded as blocked on gap 2 |
| 2026-10-11 | minor | Closed gap 4: the web build prints through the browser's print dialog (sheets drawn by CleonPDF at 150–300 dpi, one per printed page); number kept |
| 2026-10-11 | minor | Word invoice failure #773 has synthetic regression coverage; broader Office conversion remains gap 8. |
| 2026-10-11 | minor | Contributor fork: mixed-style visual regions, source-font space reuse and a read-only textless background. Embedded sfnt source faces and Mac subset Unicode mappings keep edit baselines stable; live frames follow Apply/Save geometry as text grows or shrinks. Engine/tool/UI regressions and private all-page checks cover the changes; full matching font import, CFF, range styles, shaping and private Chinese typing checks added; legacy programs and general fidelity remain open; estimates unchanged |
| 2026-10-11 | patch | Gap 2: 23 hayro-interpret and 10 hayro patches after axial and radial shadings became native gradients (backport of hayro 0.8) |
| 2026-10-11 | minor | Closed gap 1 (#774, fixed by #836; numbers kept, its interop suite moved to gap 12); gap 6 lists the fixed #799–#821 batch; gap 3 and 16 updated for #844 (same-page move), #740 (column select) and #759 (1:1 touchpad scrolling) |
| 2026-10-10 | minor | Removed the alpha markers: with the cross-app gate rule, gaps 1 and 8 are partial sub-cases, not blockers; stage alpha |
| 2026-10-10 | minor | Marked the alpha blockers (gap 1 and the Office part of gap 8) after the core-workflow gate put the stage at pre-alpha |
| 2026-10-10 | major | Created. Ranked 24 gaps from the 2026-10-10 re-measure, the open GitHub issues and the former ROADMAP.md §Where we're lacking and where we're going (renderer, hardening, fidelity, editing, Pro workflows, 1.0 polish), which this file replaces |
