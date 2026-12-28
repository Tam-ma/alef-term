//! Fonts handed over as bytes, for a caller that has no font files to read.

use alef_term::font::{Fonts, Slot, Style};
use alef_term::layout::Layouter;
use alef_term::term::{BidiMode, Terminal, Vt};

/// The bytes of the installed face a slot uses, and its family.
fn installed(slot: Slot) -> (&'static [u8], String) {
    let fonts = Fonts::new(16.0, None).expect("fonts");
    let data = fonts.faces[fonts.face_id(slot, Style::default())].data;
    let mut db = fontdb::Database::new();
    db.load_font_data(data.to_vec());
    let name = db.faces().next().expect("a face").families[0].0.clone();
    (data, name)
}

#[test]
fn bytes_draw_the_same_as_the_files_they_came_from() {
    let (mono, mono_name) = installed(Slot::Mono);
    let (arabic, arabic_name) = installed(Slot::Arabic);
    let mut files = Fonts::with_families(16.0, None, Some(&mono_name), Some(&arabic_name)).unwrap();
    let mut bytes = Fonts::with_data(16.0, None, Some(&mono_name), Some(&arabic_name), &[mono, arabic]).unwrap();

    assert_eq!((files.cell_w, files.cell_h, files.baseline), (bytes.cell_w, bytes.cell_h, bytes.baseline));
    assert_eq!(files.arabic_scale, bytes.arabic_scale);
    assert_eq!(files.arabic_family, bytes.arabic_family);

    let mut term = Terminal::new(1, 40, 0);
    Vt::new().feed(&mut term, "مرحبا بالعالم hello".as_bytes());
    let glyphs = |fonts: &mut Fonts| {
        let row = Layouter::new().layout_row(&term.grid.screen.rows[0], 40, fonts, BidiMode::Auto, true);
        row.glyphs.iter().map(|g| (g.glyph, g.x, g.px)).collect::<Vec<_>>()
    };
    assert_eq!(glyphs(&mut files), glyphs(&mut bytes));
}

#[test]
fn only_the_given_fonts_are_used() {
    let (mono, name) = installed(Slot::Mono);
    let mut fonts = Fonts::with_data(16.0, None, Some(&name), None, &[mono]).unwrap();
    for c in ['漢', 'ש', 'क'] {
        let (_, id) = fonts.pick(c, Style::default());
        assert!(std::ptr::eq(fonts.faces[id].data, mono), "{c} came from an installed font");
    }
}

#[test]
fn a_given_font_fills_in_for_characters_the_others_lack() {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let has = |f: &&fontdb::FaceInfo| {
        !f.families.iter().any(|(n, _)| n.trim_start_matches('.') == "LastResort")
            && db.with_face_data(f.id, |data, index| {
                rustybuzz::ttf_parser::Face::parse(data, index).is_ok_and(|p| p.glyph_index('中').is_some())
            }) == Some(true)
    };
    let Some(fontdb::Source::File(path)) = db.faces().find(has).map(|f| &f.source) else {
        eprintln!("no installed font has 中; not testable here");
        return;
    };
    let chinese: &'static [u8] = Vec::leak(std::fs::read(path).unwrap());
    let (mono, name) = installed(Slot::Mono);
    let mut fonts = Fonts::with_data(16.0, None, Some(&name), None, &[mono, chinese]).unwrap();
    let (_, id) = fonts.pick('中', Style::default());
    assert!(fonts.faces[id].covers('中'));
    assert!(std::ptr::eq(fonts.faces[id].data, chinese));
}

#[test]
fn no_monospace_font_is_an_error() {
    assert!(Fonts::with_data(16.0, None, None, None, &[]).is_err());
    assert!(Fonts::with_data(16.0, None, None, None, &[b"not a font"]).is_err());
}
