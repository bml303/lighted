//! Stress tests: text unlike what the other tests use, and sizes that show
//! when work grows faster than the text does. A 1 MB JSON file on one
//! line (a CycloneDX SBOM) once took 6–7 s to open, because laying out a
//! line looked at all of its colors for every word in it.
//!
//! The data is made here, from a fixed seed, rather than kept in files:
//! one-line JSON and JavaScript, many short lines, a large log, a line
//! of emoji, right-to-left and combining characters, brackets nested
//! thousands deep, and bytes of every kind for decoding.
//!
//! Two kinds of test:
//! - `survives_*`: the editor's work on the text (open, highlight, lay
//!   out, type, undo, search, brackets, formatting) finishes, without a
//!   panic, and the view stays in step with the text.
//! - `grows_linearly_*`: the same work on twice the text takes not much
//!   more than twice as long. A ratio, not a time limit, so a slow machine
//!   passes and a quadratic step does not (it takes four times as long).
//!
//! They are slow in a debug build, so they are `ignore`d; CI runs them in
//! release: `cargo test --release stress:: -- --ignored`.

use std::time::{Duration, Instant};

use glyphon::{Buffer, Cursor, FontSystem, Metrics};

use crate::editor::{Editor, TextFormat};
use crate::highlight::Highlighter;
use crate::theme::Theme;
use crate::view::doc::{set_document_text, update_document_text};
use crate::view::folds::Folds;
use crate::view::hints::Hints;

// --- the data ---------------------------------------------------------------

/// A small deterministic random number generator (xorshift), so that every
/// run gets the same data.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

/// One line of JSON of about `bytes` bytes, shaped like a CycloneDX SBOM:
/// an array of components, each with strings, numbers, nested objects and
/// arrays.
fn sbom_line(bytes: usize) -> String {
    let mut random = Random(0x5b0d);
    let names = [
        "libc6",
        "openssl",
        "zlib1g",
        "busybox",
        "ca-certificates",
        "tzdata",
    ];
    let licenses = [
        "MIT",
        "Apache-2.0",
        "GPL-2.0-only",
        "BSD-3-Clause",
        "LGPL-2.1+",
    ];
    let mut out = String::from(
        r#"{"$schema":"http://cyclonedx.org/schema/bom-1.6.schema.json","bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":["#,
    );
    let mut first = true;
    while out.len() < bytes {
        if !first {
            out.push(',');
        }
        first = false;
        let name = random.pick(&names);
        let (major, minor) = (random.below(9), random.below(40));
        out.push_str(&format!(
            r#"{{"bom-ref":"pkg:deb/debian/{name}@{major}.{minor}?arch=arm64&id={id:x}","type":"library","name":"{name}","version":"{major}.{minor}-{patch}","licenses":[{{"license":{{"id":"{license}"}}}}],"hashes":[],"properties":[{{"name":"syft:location:0:path","value":"/var/lib/dpkg/status.d/{name}"}},{{"name":"size","value":{size}}}]}}"#,
            id = random.next(),
            patch = random.below(20),
            license = random.pick(&licenses),
            size = random.below(1 << 20) as f64 / 7.0,
        ));
    }
    out.push_str("]}");
    out
}

/// One line of minified JavaScript of about `bytes` bytes.
fn minified_js(bytes: usize) -> String {
    let mut random = Random(0x0715);
    let mut out = String::new();
    let mut n = 0;
    while out.len() < bytes {
        n += 1;
        let k = random.below(1000);
        out.push_str(&match random.below(4) {
            0 => format!("function f{n}(a,b){{return a+b*0x{k:x}}}"),
            1 => format!("var v{n}=[{k},\"s{k}\",{{k:{k}}},/re{k}+/g];"),
            2 => format!("if(v{k}){{for(let i=0;i<{k};i++){{x+=`t${{i}}`}}}}else{{y=null}}"),
            _ => format!("const o{n}={{a:{k},b:'{k}',c:()=>({k}),d:[...v,{k}]}};"),
        });
    }
    out
}

/// `lines` short lines of Rust.
fn many_lines(lines: usize) -> String {
    let mut out = String::new();
    for i in 0..lines {
        out.push_str(match i % 5 {
            0 => "fn f() {\n",
            1 => "    let x = \"a string\"; // a comment\n",
            2 => "    if x.len() > 3 { return; }\n",
            3 => "}\n",
            _ => "\n",
        });
    }
    out
}

/// Lines of a log, about `bytes` of them.
fn log_lines(bytes: usize) -> String {
    let mut random = Random(0x106);
    let levels = ["INFO", "DEBUG", "WARN", "ERROR"];
    let mut out = String::new();
    let mut n = 0;
    while out.len() < bytes {
        n += 1;
        out.push_str(&format!(
            "2026-12-13T07:{:02}:{:02}Z {} [worker-{}] request {n} handled in {} ms\n",
            random.below(60),
            random.below(60),
            random.pick(&levels),
            random.below(16),
            random.below(500),
        ));
    }
    out
}

/// One line of about `chars` characters from many scripts: emoji (with
/// skin tones and joiners), flags, CJK, Arabic and Hebrew (right to
/// left), combining accents, zero-width and other unusual spaces, tabs.
fn world_line(chars: usize) -> String {
    let mut random = Random(0x3071d);
    let pieces = [
        "👩‍👩‍👧‍👦",
        "👍🏽",
        "🇨🇭",
        "🏳️‍🌈",
        "漢字",
        "かな",
        "한국어",
        "مرحبا بالعالم",
        "שלום עולם",
        "e\u{301}",
        "a\u{308}\u{332}",
        "\u{200b}",
        "\u{200d}",
        "\u{a0}",
        "\u{2028}",
        "\u{202e}",
        "\t",
        " ",
        "ascii",
        "(",
        ")",
        "{",
        "}",
        "Ω≈ç√",
        "\u{fffd}",
        "𝔘𝔫𝔦𝔠𝔬𝔡𝔢",
    ];
    let mut out = String::new();
    let mut count = 0;
    while count < chars {
        let piece = random.pick(&pieces);
        count += piece.chars().count();
        out.push_str(piece);
    }
    out
}

/// JSON nested `depth` levels deep: arrays and objects in turn, on one
/// line, around a number.
fn deep_json(depth: usize) -> String {
    let mut out = String::new();
    for level in 0..depth {
        out.push_str(if level % 2 == 0 { "[" } else { "{\"k\":" });
    }
    out.push('1');
    for level in (0..depth).rev() {
        out.push(if level % 2 == 0 { ']' } else { '}' });
    }
    out
}

// --- the editor's work on it --------------------------------------------------

/// A document as a pane shows it: the text, its colors and its layout.
struct Pane {
    editor: Editor,
    theme: Theme,
    font_system: FontSystem,
    buffer: Buffer,
    highlighter: Highlighter,
    hints: Hints,
    folds: Folds,
}

impl Pane {
    /// `text` opened as a file named `name` (written to a temporary
    /// folder and read as lighted reads files), laid out as far as is
    /// shown.
    fn open(name: &str, text: &str, font_system: FontSystem) -> Pane {
        Pane::open_timed(name, text, font_system).0
    }

    /// `open`, and how long it took, from the file on the disk to the
    /// layout. The file is read once before the clock starts: a virus
    /// scanner looks at a new file when it is first read, which on Windows
    /// took longer than all the rest, but not every time.
    fn open_timed(name: &str, text: &str, font_system: FontSystem) -> (Pane, Duration) {
        let theme = Theme::default();
        let dir = std::env::temp_dir().join(format!(
            "lighted-stress-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::read(&path).unwrap();
        let start = Instant::now();
        let editor = Editor::load(Some(&path));
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            !editor.read_only || editor.broken.is_some(),
            "{name} opens as text"
        );
        let mut font_system = font_system;
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(1200.0), Some(800.0));
        let highlighter = Highlighter::new(editor.colored_path(), &theme);
        let mut pane = Pane {
            editor,
            theme,
            font_system,
            buffer,
            highlighter,
            hints: Hints::default(),
            folds: Folds::default(),
        };
        set_document_text(
            &mut pane.buffer,
            &mut pane.highlighter,
            &pane.editor,
            &pane.theme,
            &pane.hints,
            &pane.folds,
        );
        pane.buffer.shape_until_scroll(&mut pane.font_system, false);
        let took = start.elapsed();
        (pane, took)
    }

    /// Change the text with `change`, then bring the view up to date as
    /// the window does: in place, or from scratch when the changes are no
    /// longer on record (a large one). Returns what `change` does.
    fn change<T>(&mut self, change: impl FnOnce(&mut Editor) -> T) -> T {
        let seen = self.editor.revision();
        let result = change(&mut self.editor);
        match self.editor.changes_since(seen) {
            Some(changes) => update_document_text(
                &mut self.buffer,
                &mut self.highlighter,
                &self.editor,
                &self.theme,
                changes,
                &mut self.hints,
                &mut self.folds,
            ),
            None => set_document_text(
                &mut self.buffer,
                &mut self.highlighter,
                &self.editor,
                &self.theme,
                &self.hints,
                &self.folds,
            ),
        }
        self.buffer.shape_until_scroll(&mut self.font_system, false);
        self.assert_in_step();
        result
    }

    /// Lay out as far as the cursor, which also scrolls to it.
    fn show_cursor(&mut self) {
        let at = self.editor.cursor;
        let cursor = Cursor::new(at.line, at.index);
        self.buffer
            .shape_until_cursor(&mut self.font_system, cursor, false);
    }

    /// The view holds the document's text, line for line.
    fn assert_in_step(&self) {
        let lines = self.editor.lines();
        assert_eq!(self.buffer.lines.len(), lines.len());
        for (row, line) in lines.iter().enumerate() {
            assert!(self.buffer.lines[row].text() == line, "row {row} differs");
        }
    }

    /// The longest line, and a place in the middle of it between two
    /// characters.
    fn middle_of_longest_line(&self) -> (usize, usize) {
        let lines = self.editor.lines();
        let row = (0..lines.len())
            .max_by_key(|&row| lines[row].len())
            .unwrap_or(0);
        let line = &lines[row];
        let mut index = line.len() / 2;
        while !line.is_char_boundary(index) {
            index -= 1;
        }
        (row, index)
    }
}

/// Everything the editor does with a document, on `text` (a file named
/// `name`): what it must survive.
fn exercise(name: &str, text: &str) {
    let mut pane = Pane::open(name, text, FontSystem::new());
    pane.assert_in_step();
    let opened = pane.editor.text();

    // To the end, and back.
    let last = pane.editor.lines().len() - 1;
    let end = pane.editor.lines()[last].len();
    pane.editor.set_cursor(last, end, false);
    pane.show_cursor();
    pane.editor.set_cursor(0, 0, false);
    pane.show_cursor();

    // Type in the middle of the longest line, a line break too.
    let (row, index) = pane.middle_of_longest_line();
    pane.editor.set_cursor(row, index, false);
    pane.show_cursor();
    pane.change(|editor| editor.type_text("x\"{[é😀"));
    pane.change(|editor| editor.insert_newline());
    pane.change(|editor| editor.backspace());

    // Brackets and syntax around there.
    let (row, index) = pane.middle_of_longest_line();
    let highlighter = &pane.highlighter;
    if let Some(at) = crate::highlight::bracket_near(&pane.editor.lines()[row], index) {
        highlighter.matching_bracket(row, at);
    }
    highlighter.enclosing_brackets(row, index);
    let mut range = ((row, index), (row, index));
    while let Some(larger) = highlighter.larger_syntax(range.0, range.1) {
        assert!(larger != range, "expand selection must grow");
        range = larger;
    }

    // Search.
    crate::find::find_matches(pane.editor.lines(), "a");
    crate::find::find_matches(pane.editor.lines(), "😀");

    // Formatting (JSON), then undo and redo everything.
    if name.ends_with(".json") {
        let indent = pane.editor.indent_unit();
        let formatted = crate::json_format::format(&pane.editor.text(), &indent, "");
        assert_eq!(
            crate::json_format::format(&formatted, &indent, ""),
            formatted
        );
        pane.change(|editor| {
            editor.replace_text(&formatted);
        });
        pane.editor
            .set_cursor(pane.editor.lines().len() - 1, 0, false);
        pane.show_cursor();
    }
    while pane.change(Editor::undo) {}
    assert!(
        pane.editor.text() == opened,
        "undoing everything gives back the text"
    );
    while pane.change(Editor::redo) {}
    pane.editor.select_all();
    pane.change(|editor| editor.insert_text(""));
}

/// `work` on `size` and on twice that: the second may take at most three
/// times as long (linear work takes twice as long, quadratic four times).
/// Sizes are chosen for the first to take some milliseconds at least, so
/// the timer's resolution and noise do not decide.
///
/// Each time is the best of three runs, the sizes in turn, as a processor
/// may change its speed meanwhile (a laptop on its battery). Should it do
/// so in the middle, they are measured again: work that does grow too fast
/// does so every time.
fn assert_grows_linearly(what: &str, size: usize, work: impl Fn(usize) -> Duration) {
    let mut tries = 3;
    loop {
        let (mut small, mut large) = (Duration::MAX, Duration::MAX);
        for _ in 0..3 {
            small = small.min(work(size));
            large = large.min(work(size * 2));
        }
        let ratio = large.as_secs_f64() / small.as_secs_f64().max(0.002);
        println!("{what}: {small:?} for {size}, {large:?} for twice that ({ratio:.2}×)");
        if ratio < 3.0 {
            return;
        }
        tries -= 1;
        assert!(
            tries > 0,
            "{what}: twice the size took {ratio:.1} times as long ({small:?}, then {large:?})"
        );
    }
}

/// How long opening `text` takes: colors and layout of what is shown.
fn time_open(name: &str, text: &str) -> Duration {
    Pane::open_timed(name, text, FontSystem::new()).1
}

// --- the tests ------------------------------------------------------------------

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_one_line_json() {
    exercise("sbom.cdx.json", &sbom_line(1 << 20));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_minified_javascript() {
    exercise("bundle.min.js", &minified_js(1 << 20));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_many_lines() {
    // (Under `LARGE_FILE`, so that it is colored.)
    exercise("big.rs", &many_lines(250_000));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_a_large_file() {
    let text = log_lines(3 * crate::editor::LARGE_FILE);
    assert!(Pane::open("app.rs", &text, FontSystem::new()).editor.large);
    exercise("app.rs", &text);
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_a_line_too_long() {
    // 20 MB of JSON on one line: laid out whole, it took 5 s and 5 GB.
    let text = sbom_line(5 * crate::editor::LONG_LINE);
    let start = Instant::now();
    let mut pane = Pane::open("sbom.cdx.json", &text, FontSystem::new());
    println!(
        "a {} MB line opened in {:?}",
        text.len() >> 20,
        start.elapsed()
    );
    assert!(pane.editor.read_only && pane.editor.broken.is_some());
    pane.assert_in_step();
    // To the end, and back.
    let last = pane.editor.lines().len() - 1;
    pane.editor.set_cursor(last, 0, false);
    pane.show_cursor();
    pane.editor.set_cursor(0, 0, false);
    pane.show_cursor();
    crate::find::find_matches(pane.editor.lines(), "a");

    // Formatted, it is an ordinary document.
    let start = Instant::now();
    let formatted = crate::json_format::format(&pane.editor.whole_text(), "  ", "");
    assert!(pane.change(|editor| editor.make_whole(&formatted)));
    println!("formatted in {:?}", start.elapsed());
    assert!(!pane.editor.read_only && pane.editor.text() == formatted);
    let last = pane.editor.lines().len() - 1;
    pane.editor.set_cursor(last, 0, false);
    pane.show_cursor();
    pane.change(|editor| editor.type_text("x"));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_a_line_of_every_script() {
    let line = world_line(100_000);
    exercise("world.txt", &line);
    // The same in a file that is colored (Markdown), several lines of it.
    exercise("world.md", &format!("# {line}\n\n{line}\n- {line}\n"));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_deep_nesting() {
    exercise("deep.json", &deep_json(5_000));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn survives_odd_line_breaks_and_no_final_one() {
    exercise("breaks.json", "[1,\r\n2,\n\n\n3,\r\n\r\n4]");
    exercise("empty.json", "");
    exercise("blank.json", "\n\n\n");
    exercise("spaces.txt", &" ".repeat(100_000));
    exercise("tabs.txt", &"\t".repeat(100_000));
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn decoding_any_bytes_survives_and_writes_back_the_same_text() {
    let mut random = Random(0xb17e5);
    let mut inputs: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![0xef, 0xbb, 0xbf], // a byte-order mark alone
        vec![0xff, 0xfe, b'a', 0, b'\r', 0, b'\n', 0], // UTF-16 LE
        vec![0xfe, 0xff, 0, b'a', 0xd8], // UTF-16 BE, cut short
        b"a\rb\r\nc\n".to_vec(), // a lone CR among the others
        b"caf\xe9 \x80\x9f".to_vec(), // Windows-1252
        b"text\0with a NUL".to_vec(),
    ];
    for length in [1, 2, 3, 7, 64, 1000, 100_000] {
        for kind in 0..3 {
            inputs.push(
                (0..length)
                    .map(|_| match kind {
                        0 => random.next() as u8,
                        // Mostly text, now and then something else.
                        1 if random.below(50) == 0 => random.next() as u8,
                        1 => {
                            let text = b"ab {}\r\n\t\"";
                            text[random.below(text.len())]
                        }
                        _ => [0xc3, 0xa9, 0xe2, 0x82, 0xac, b'\r', b'\n'][random.below(7)],
                    })
                    .collect(),
            );
        }
    }
    for bytes in inputs {
        let Some((format, text)) = TextFormat::decode(&bytes) else {
            continue;
        };
        let written = format
            .bytes(&text)
            .unwrap_or_else(|c| panic!("{c:?} was read but cannot be written ({format:?})"));
        let (again, text_again) = TextFormat::decode(&written).expect("what was written is text");
        assert_eq!(text_again, text, "{format:?}");
        assert_eq!(again.encoding, format.encoding);
    }
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn grows_linearly_opening_a_long_colored_line() {
    // This was quadratic (cosmic-text, see vendor/cosmic-text/LIGHTED.md).
    // (Large enough for the old quadratic shaping to show plainly: 4×.)
    assert_grows_linearly("opening one-line JSON", 400_000, |size| {
        time_open("a.json", &sbom_line(size))
    });
    assert_grows_linearly("opening minified JavaScript", 200_000, |size| {
        time_open("a.js", &minified_js(size))
    });
    assert_grows_linearly("opening a line of every script", 20_000, |size| {
        time_open("a.txt", &world_line(size))
    });
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn grows_linearly_opening_many_lines_and_deep_nesting() {
    assert_grows_linearly("opening many lines", 100_000, |lines| {
        time_open("a.rs", &many_lines(lines))
    });
    assert_grows_linearly("opening deep nesting", 2_000, |depth| {
        time_open("a.json", &deep_json(depth))
    });
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn grows_linearly_typing_in_a_long_line() {
    assert_grows_linearly("a keystroke in one-line JSON", 200_000, |size| {
        let mut pane = Pane::open("a.json", &sbom_line(size), FontSystem::new());
        let (row, index) = pane.middle_of_longest_line();
        pane.editor.set_cursor(row, index, false);
        pane.show_cursor();
        let start = Instant::now();
        pane.change(|editor| editor.type_text("1"));
        pane.show_cursor();
        start.elapsed()
    });
}

#[test]
#[ignore = "slow in a debug build: cargo test --release stress:: -- --ignored"]
fn grows_linearly_formatting_json() {
    assert_grows_linearly("formatting one-line JSON", 500_000, |size| {
        let text = sbom_line(size);
        let start = Instant::now();
        let formatted = crate::json_format::format(&text, "  ", "");
        let took = start.elapsed();
        assert!(formatted.len() > text.len());
        took
    });
    assert_grows_linearly("formatting and showing one-line JSON", 200_000, |size| {
        let mut pane = Pane::open("a.json", &sbom_line(size), FontSystem::new());
        let start = Instant::now();
        let formatted = crate::json_format::format(&pane.editor.text(), "  ", "");
        pane.change(|editor| {
            editor.replace_text(&formatted);
        });
        start.elapsed()
    });
}
