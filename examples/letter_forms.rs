//! What the terminal draws for lines of text, as an adapter for
//! <https://github.com/bilarabiya/arabic-terminal-tests>:
//!
//! ```sh
//! python3 check.py cargo run --release --example letter_forms
//! python3 check.py cargo run --release --example letter_forms -- Regular.ttf Arabic.ttf
//! ```
//!
//! Each line read is a number of columns, a tab, and a text. Each line written
//! lists the rows on the screen: the letters from left to right, and the form
//! each was drawn in. Both are read from the glyphs of a drawn frame, with the
//! terminal's own policies left on.

use alef_term::font::{is_arabic, Fonts, Slot, Style};
use alef_term::grid::Attrs;
use alef_term::render::{Canvas, DrawOpts, Renderer};
use alef_term::term::{Terminal, Vt};
use std::io::BufRead;

/// The glyphs of the letter at byte `at` when the font draws `text`.
fn glyphs_of(fonts: &Fonts, text: &str, at: usize) -> Vec<u16> {
    let face = &fonts.faces[fonts.face_id(Slot::Arabic, Style::default())];
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(rustybuzz::Direction::RightToLeft);
    buffer.set_script(rustybuzz::script::ARABIC);
    let out = rustybuzz::shape(&face.hb, &[], buffer);
    // A joiner is drawn as an empty glyph beside the letter.
    let empty = [' ', '\u{200d}'].map(|c| face.hb.glyph_index(c).map(|g| g.0));
    out.glyph_infos().iter().filter(|g| g.cluster as usize == at).map(|g| g.glyph_id as u16)
        .filter(|&g| !empty.contains(&Some(g))).collect()
}

/// The form a letter was drawn in, found by asking the font for each: a joiner
/// stands in for a neighbour that joins. `after` is the alef a lam runs into,
/// which many fonts draw as a pair of its own.
///
/// A letter such as dal joins on one side only and has two shapes, not four.
/// They are its isolated and its final form, so those are tried first.
fn form(fonts: &Fonts, letter: char, after: Option<char>, drawn: &[u16]) -> Option<&'static str> {
    let next = after.unwrap_or('\u{200d}');
    let alone = if after.is_some() { None } else { Some(format!("{letter}")) };
    let unjoined = if after.is_some() { None } else { Some(format!("ا{letter}")) };
    let joined = if after.is_some() { None } else { Some(format!("\u{200d}{letter}")) };
    let forms = [
        ("isolated", alone, 0),
        // Some fonts draw a heh that ends a word unlike one with no word.
        ("isolated", unjoined, 2),
        ("final", joined, 3),
        ("initial", Some(format!("{letter}{next}")), 0),
        ("medial", Some(format!("\u{200d}{letter}{next}")), 3),
    ];
    forms.into_iter().find_map(|(name, text, at)| {
        let glyphs = glyphs_of(fonts, &text?, at);
        // The marks of a letter are in its cell too.
        (!glyphs.is_empty() && glyphs.iter().all(|g| drawn.contains(g))).then_some(name)
    })
}

/// Whether a letter has forms at all: hamza alone and the kashida do not.
fn has_forms(c: char) -> bool {
    is_arabic(c) && c.is_alphabetic() && !matches!(c, 'ء' | 'ـ')
}

/// One row on the screen as JSON: its first letter is number `first`.
fn row(term: &Terminal, renderer: &Renderer, fonts: &Fonts, line: usize, first: usize, letters: usize) -> (String, usize) {
    let cells = &term.grid.screen.rows[line].cells;
    let layout = renderer.row_layout(line).expect("drawn");
    let shown: Vec<usize> = (0..cells.len()).filter(|&i| !cells[i].attrs.contains(Attrs::WIDE_SPACER)).take(letters).collect();
    let number = |cell: usize| shown.iter().position(|&c| c == cell).map(|i| first + i);

    let order: Vec<usize> = layout.visual_cells.iter().filter_map(|&cell| number(cell)).collect();
    // The columns say where a letter should be; the ink says where it is.
    let mut inked: Vec<(f32, usize)> = shown.iter().filter(|&&cell| cells[cell].ch != ' ').filter_map(|&cell| {
        layout.glyphs.iter().filter(|g| g.cell == cell).map(|g| g.x).reduce(f32::min).map(|x| (x, first + shown.iter().position(|&c| c == cell).unwrap()))
    }).collect();
    inked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let by_ink: Vec<usize> = inked.iter().map(|i| i.1).collect();
    let by_column: Vec<usize> = order.iter().copied().filter(|n| by_ink.contains(n)).collect();
    if by_ink != by_column {
        eprintln!("row {line}: the ink is in another order than the columns: {by_ink:?} {by_column:?}");
    }

    let mut forms: Vec<&str> = Vec::new();
    for (i, &cell) in shown.iter().enumerate() {
        let c = cells[cell].ch;
        if !has_forms(c) {
            forms.push("none");
            continue;
        }
        let drawn = |cell: usize| layout.glyphs.iter().filter(|g| g.cell == cell).map(|g| g.glyph).collect::<Vec<u16>>();
        let alef = |c: char| matches!(c, 'ا' | 'أ' | 'إ' | 'آ');
        let before = i.checked_sub(1).map(|i| cells[shown[i]].ch);
        let after = shown.get(i + 1).map(|&next| cells[next].ch);
        let found = if before == Some('ل') && alef(c) {
            // Either half of a pair or, without a glyph, part of the lam's.
            let pairs = [format!("ل{c}"), format!("\u{200d}ل{c}")].map(|text| {
                let at = text.len() - c.len_utf8();
                glyphs_of(fonts, &text, at)
            });
            if pairs.contains(&drawn(cell)) { Some("final") } else { form(fonts, c, None, &drawn(cell)) }
        } else {
            form(fonts, c, after.filter(|&next| c == 'ل' && alef(next)), &drawn(cell))
        };
        if found.is_none() {
            eprintln!("row {line}: {c} was drawn with glyphs {:?}, which is none of its forms", drawn(cell));
        }
        forms.push(found.unwrap_or("unknown"));
    }
    let quoted: Vec<String> = forms.iter().map(|f| format!("\"{f}\"")).collect();
    (format!("{{\"order\": {order:?}, \"forms\": [{}]}}", quoted.join(", ")), shown.len())
}

fn main() -> anyhow::Result<()> {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let mut fonts = if files.is_empty() {
        Fonts::new(16.0, None)?
    } else {
        let mut data: Vec<&'static [u8]> = Vec::new();
        for file in &files {
            data.push(Vec::leak(std::fs::read(file)?));
        }
        Fonts::with_data(16.0, None, None, None, &data)?
    };
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let (cols, text) = line.split_once('\t').ok_or_else(|| anyhow::anyhow!("no tab in {line:?}"))?;
        let cols: usize = cols.parse()?;
        let mut term = Terminal::new(24, cols, 0);
        Vt::new().feed(&mut term, text.as_bytes());

        let mut renderer = Renderer::new();
        let (width, height) = ((cols as f32 * fonts.cell_w) as usize + 24, (24.0 * fonts.cell_h) as usize + 20);
        let mut buf = vec![0; width * height];
        renderer.draw(&mut Canvas { buf: &mut buf, width, height }, &term, &mut fonts, &DrawOpts::default());

        // Trailing blanks are letters only as far as the cursor got.
        let (mut rows, mut first) = (Vec::new(), 0);
        let last = term.grid.screen.cursor.row;
        for at in 0..=last {
            let letters = if at < last || term.grid.screen.cursor.pending_wrap { cols } else { term.grid.screen.cursor.col };
            let cells = &term.grid.screen.rows[at].cells;
            let letters = cells.iter().take(letters).filter(|c| !c.attrs.contains(Attrs::WIDE_SPACER)).count();
            let (json, shown) = row(&term, &renderer, &fonts, at, first, letters);
            rows.push(json);
            first += shown;
        }
        println!("[{}]", rows.join(", "));
    }
    Ok(())
}
