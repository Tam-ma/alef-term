//! Alef's terminal core behind plain WebAssembly exports, for a canvas.
//!
//! One instance of the module is one terminal. WebAssembly memory never
//! shrinks, so dropping the instance is what frees a closed terminal.
//!
//! Text and bytes go in through [`alloc`] and come out through a buffer read
//! with [`out_ptr`]; an export that fills it returns its length. Positions are
//! in canvas pixels. `web/alef.js` is the other side of this file.

use alef_term::color::{find_theme, Palette};
use alef_term::font::Fonts;
use alef_term::grid::Attrs;
use alef_term::input::paste_bytes;
use alef_term::keys::{self, Key, KeyContext, Mods, NamedKey};
use alef_term::mouse::{self, BTN_LEFT, BTN_NONE, BTN_WHEEL_DOWN, BTN_WHEEL_UP, MOTION};
use alef_term::render::{Canvas, DrawOpts, Renderer};
use alef_term::scroll::Scroller;
use alef_term::search::{Index, Search};
use alef_term::selection::{
    keep_selection, link_target, logical_line, selected_text, url_at, word_at, LinkTarget, Selection, Span,
};
use alef_term::term::{BidiMode, CursorShape, Modes, Terminal, Vt};
use std::cell::RefCell;
use std::time::Duration;

/// Space around the text, in canvas pixels at a scale of 1.
const PAD: f32 = 6.0;

pub struct View {
    term: Terminal,
    vt: Vt,
    fonts: Fonts,
    renderer: Renderer,
    scroll: Scroller,
    selection: Option<Selection>,
    selecting: bool,
    /// The button a program was told is down.
    held: Option<u8>,
    /// The last cell reported to a program, so each is reported once.
    reported: Option<(usize, usize)>,
    wheel: f32,
    hover: Option<Span>,
    search: Option<Search>,
    index: Index,
    epoch: u64,
    due: Option<Duration>,
    width: usize,
    height: usize,
    raw: Vec<u32>,
    /// The frame as the canvas takes it, and which of its rows are new.
    rgba: Vec<u32>,
    fresh: (usize, usize),
    out: Vec<u8>,
}

/// A place on the screen, both as text and as a program counts it.
struct Hit {
    row: usize,
    line: usize,
    cell: usize,
}

impl View {
    pub fn new(cols: usize, rows: usize, scrollback: usize, px: f32, scale: f32, fonts: &[&'static [u8]]) -> Option<View> {
        let fonts = Fonts::with_data(px * scale, None, None, None, fonts).ok()?;
        let mut renderer = Renderer::new();
        renderer.pad_x = (PAD * scale).round();
        renderer.pad_y = (PAD * scale).round();
        let mut view = View {
            term: Terminal::new(rows.max(1), cols.max(1), scrollback),
            vt: Vt::new(),
            fonts,
            renderer,
            scroll: Scroller::default(),
            selection: None,
            selecting: false,
            held: None,
            reported: None,
            wheel: 0.0,
            hover: None,
            search: None,
            index: Index::default(),
            epoch: 0,
            due: None,
            width: 0,
            height: 0,
            raw: Vec::new(),
            rgba: Vec::new(),
            fresh: (0, 0),
            out: Vec::new(),
        };
        view.measure();
        Some(view)
    }

    /// Size the picture for the grid and the font.
    fn measure(&mut self) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        self.width = (self.term.grid.cols as f32 * cw + 2.0 * self.renderer.pad_x) as usize;
        self.height = (self.term.grid.rows as f32 * ch + 2.0 * self.renderer.pad_y) as usize;
        self.raw = vec![0; self.width * self.height];
        self.rgba = vec![0; self.width * self.height];
        self.term.set_cell_px(cw, ch);
        self.term.prune_images();
    }

    pub fn resize(&mut self, cols: usize, rows: usize, px: f32, scale: f32) {
        if self.fonts.size_px != px * scale {
            self.fonts.set_size(px * scale);
            self.renderer.pad_x = (PAD * scale).round();
            self.renderer.pad_y = (PAD * scale).round();
        }
        let (cols, rows) = (cols.max(1), rows.max(1));
        if (cols, rows) != (self.term.grid.cols, self.term.grid.rows) {
            keep_selection(&mut self.term, &mut self.selection, |term| term.resize(rows, cols));
            self.epoch += 1;
            self.scroll.shift(0.0, self.scroll_max());
        }
        self.measure();
    }

    /// Output from the program. Answers it asks for are left in `out`.
    pub fn feed(&mut self, bytes: &[u8]) {
        let at_bottom = self.scroll.at_bottom();
        let before = self.term.grid.scrolled;
        let vt = &mut self.vt;
        keep_selection(&mut self.term, &mut self.selection, |term| vt.feed(term, bytes));
        self.epoch += 1;
        if at_bottom {
            self.scroll.snap_to_bottom();
        } else {
            // The view stays on its text while lines go into the history.
            let retired = self.term.grid.scrolled.saturating_sub(before) as f32;
            self.scroll.shift(retired, self.scroll_max());
        }
        self.out = std::mem::take(&mut self.term.replies);
    }

    fn scroll_max(&self) -> f32 {
        if self.term.grid.in_alt() { 0.0 } else { self.term.grid.scrollback.len() as f32 }
    }

    /// Draw a frame. `now` and `dt` are in milliseconds. True while the view
    /// is still moving or a search waits for its turn, so another is needed.
    pub fn draw(&mut self, focused: bool, cursor_on: bool, now: f64, dt: f32) -> bool {
        let moving = self.scroll.step(dt / 1000.0, self.scroll_max());
        self.term.grid.view_offset = self.scroll.offset();
        self.renderer.scroll_frac = self.scroll.frac();
        self.renderer.scrollbar_alpha = if self.scroll.at_bottom() { 0.0 } else { 1.0 };
        let clock = || Duration::from_secs_f64(now / 1000.0);
        let waiting = self.search.as_mut()
            .and_then(|s| s.refresh_by(&mut self.index, &self.term.grid, self.epoch, &mut self.due, clock));
        let opts = DrawOpts {
            selection: self.selection,
            focused,
            cursor_on,
            cursor_shape: CursorShape::Bar,
            hover_link: self.hover,
            highlights: self.search.as_ref().map_or(&[], |s| s.spans.as_slice()),
            current: self.search.as_ref().map_or(&[], |s| s.current_spans()),
            ..Default::default()
        };
        let mut canvas = Canvas { buf: &mut self.raw, width: self.width, height: self.height };
        self.renderer.draw(&mut canvas, &self.term, &mut self.fonts, &opts);
        self.convert();
        moving || waiting.is_some()
    }

    /// Turn the frame into the byte order of a canvas, noting which rows
    /// differ from the last one: a key press changes a line of text, and only
    /// that has to be handed to the browser.
    fn convert(&mut self) {
        let (mut from, mut to) = (self.height, 0);
        for (y, (raw, rgba)) in self.raw.chunks_exact(self.width).zip(self.rgba.chunks_exact_mut(self.width)).enumerate() {
            let mut changed = 0;
            for (p, q) in raw.iter().zip(rgba) {
                let new = 0xff00_0000 | (p & 0xff) << 16 | (p & 0xff00) | (p >> 16 & 0xff);
                changed |= new ^ *q;
                *q = new;
            }
            if changed != 0 {
                from = from.min(y);
                to = y + 1;
            }
        }
        self.fresh = (from.min(to), to);
    }

    /// The characters none of the fonts has, as JSON: where each is on the
    /// canvas, its text and its colour. The browser draws them with its own.
    pub fn missing(&mut self) {
        let mut json = String::from("[");
        let grid = &self.term.grid;
        for row in 0..grid.rows {
            let Some(layout) = self.renderer.row_layout(row) else { continue };
            let cells = &grid.viewport_row(row).cells;
            for g in layout.glyphs.iter().filter(|g| g.glyph == 0) {
                let Some(cell) = cells.get(g.cell) else { continue };
                if cell.attrs.contains(Attrs::HIDDEN) || cell.ch.is_control() || matches!(cell.ch, '"' | '\\') {
                    continue;
                }
                let (x, w) = layout.span(layout.column_of(g.cell), self.fonts.cell_w);
                let wide = if cell.attrs.contains(Attrs::WIDE_LEADING) { self.fonts.cell_w } else { 0.0 };
                let ink = self.term.palette.resolve(if cell.attrs.contains(Attrs::INVERSE) { cell.bg } else { cell.fg }, true);
                let text: String = std::iter::once(cell.ch).chain(cell.marks().iter().copied()).collect();
                let y = self.renderer.pad_y + (row as f32 + self.renderer.scroll_frac) * self.fonts.cell_h;
                if json.len() > 1 {
                    json.push(',');
                }
                json.push_str(&format!("[{},{},{},{},\"{text}\"]", self.renderer.pad_x + x, y.round(), w + wide, ink.pack()));
            }
        }
        json.push(']');
        self.out = json.into_bytes();
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        let grid = &self.term.grid;
        let row = (((y - self.renderer.pad_y) / self.fonts.cell_h).floor().max(0.0) as usize).min(grid.rows - 1);
        let x = (x - self.renderer.pad_x).max(0.0);
        let last = grid.cols - 1;
        let cell = match self.renderer.row_layout(row) {
            Some(layout) => layout.cell_at(layout.column_at(x, self.fonts.cell_w).min(last)),
            None => ((x / self.fonts.cell_w) as usize).min(last),
        };
        Hit { row, line: (grid.viewport_top() + row as isize).max(0) as usize, cell }
    }

    /// Whether the program asked for the mouse. Never while the view is in the
    /// history, which the program knows nothing about.
    fn grabbed(&self) -> bool {
        self.term.modes.intersects(Modes::MOUSE_CLICK | Modes::MOUSE_DRAG | Modes::MOUSE_MOTION)
            && self.term.grid.view_offset == 0
    }

    fn report(&mut self, button: u8, pressed: bool, at: &Hit, mods: Mods) {
        let sgr = self.term.modes.contains(Modes::MOUSE_SGR);
        self.out.extend(mouse::encode(button, pressed, at.row, at.cell, mods, sgr).unwrap_or_default());
    }

    /// A button pressed: for the program, or to select. Shift always selects.
    pub fn press(&mut self, x: f32, y: f32, button: u8, clicks: u32, mods: Mods) {
        self.out.clear();
        let at = self.hit(x, y);
        if self.grabbed() && !mods.shift {
            self.held = Some(button);
            self.reported = Some((at.row, at.cell));
            return self.report(button, true, &at, mods);
        }
        if button != BTN_LEFT {
            return;
        }
        let here = (at.line, at.cell);
        self.selecting = clicks == 1;
        self.selection = match clicks {
            1 => Some(Selection { start: here, end: here, block: mods.alt }),
            2 => word_at(&self.term, at.line, at.cell)
                .map(|w| Selection { start: (w.line, w.start), end: (w.line, w.end - 1), block: false }),
            _ => {
                let (first, last) = logical_line(&self.term, at.line);
                Some(Selection { start: (first, 0), end: (last, self.term.grid.cols - 1), block: false })
            }
        };
    }

    pub fn drag(&mut self, x: f32, y: f32, mods: Mods) {
        self.out.clear();
        let at = self.hit(x, y);
        if self.selecting {
            if let Some(selection) = &mut self.selection {
                selection.end = (at.line, at.cell);
            }
        } else if self.grabbed() && !mods.shift && self.reported != Some((at.row, at.cell)) {
            let any = self.term.modes.contains(Modes::MOUSE_MOTION);
            if any || (self.held.is_some() && self.term.modes.contains(Modes::MOUSE_DRAG)) {
                self.reported = Some((at.row, at.cell));
                self.report(MOTION + self.held.unwrap_or(BTN_NONE), true, &at, mods);
            }
        }
    }

    pub fn release(&mut self, x: f32, y: f32, mods: Mods) {
        self.out.clear();
        if std::mem::take(&mut self.selecting) {
            // A click without a drag selects nothing.
            self.selection = self.selection.filter(|s| s.start != s.end);
        }
        if let Some(button) = self.held.take() {
            let at = self.hit(x, y);
            self.report(button, false, &at, mods);
        }
    }

    /// The wheel by `lines`, positive into the history: for the program when
    /// it has the mouse, as arrow keys on a full screen, or our own scrollback.
    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, mods: Mods) {
        self.out.clear();
        let grabbed = self.grabbed() && !mods.shift;
        let alt = self.term.grid.in_alt();
        if !grabbed && !alt {
            return self.scroll.nudge(lines);
        }
        if lines.signum() != self.wheel.signum() {
            self.wheel = 0.0;
        }
        self.wheel += lines;
        let whole = self.wheel.trunc();
        self.wheel -= whole;
        let at = self.hit(x, y);
        for _ in 0..(whole.abs() as usize).min(32) {
            if grabbed {
                self.report(if whole > 0.0 { BTN_WHEEL_UP } else { BTN_WHEEL_DOWN }, true, &at, mods);
            } else if self.term.modes.contains(Modes::ALT_SCROLL) {
                let arrow = if whole > 0.0 { NamedKey::ArrowUp } else { NamedKey::ArrowDown };
                self.out.extend(keys::encode(Key::Named(arrow), None, Mods::default(), self.key_context()).unwrap_or_default());
            }
        }
    }

    fn key_context(&self) -> KeyContext {
        KeyContext { app_cursor: self.term.modes.contains(Modes::APP_CURSOR), kitty_flags: self.term.kitty_flags() }
    }

    /// A key by its names in the browser, `KeyboardEvent.key` and `.code`.
    pub fn key(&mut self, name: &str, code: &str, mods: Mods) {
        let latin;
        let key = match named(name) {
            Some(named) => Key::Named(named),
            None if name.chars().count() != 1 => Key::Named(NamedKey::Silent),
            // Ctrl with a letter of an Arabic layout is the letter printed on
            // the same key: Ctrl+C stays Ctrl+C.
            None if mods.ctrl && name >= "\u{370}" => {
                latin = latin_key(code).unwrap_or(name.to_string());
                Key::Character(&latin)
            }
            None => Key::Character(name),
        };
        self.out = keys::encode(key, Some(name).filter(|n| n.chars().count() == 1), mods, self.key_context()).unwrap_or_default();
        self.typed();
    }

    /// Text typed, or composed by an input method.
    pub fn text(&mut self, text: &str) {
        self.out = text.as_bytes().to_vec();
        self.typed();
    }

    pub fn paste(&mut self, text: &str) {
        self.out = paste_bytes(text, self.term.modes.contains(Modes::BRACKETED_PASTE));
        self.typed();
    }

    /// Typing goes back to the live screen and drops the selection.
    fn typed(&mut self) {
        if !self.out.is_empty() {
            self.scroll.snap_to_bottom();
            self.selection = None;
        }
    }

    pub fn selected(&mut self) {
        self.out = self.selection.map(|s| selected_text(&self.term, s)).unwrap_or_default().into_bytes();
    }

    /// The web address under a point, which is underlined while it is there.
    /// Other kinds of links are left out: a program chooses where they go.
    pub fn link(&mut self, x: f32, y: f32, on: bool) {
        self.out.clear();
        let at = self.hit(x, y);
        let found = if on { url_at(&self.term, at.line, at.cell) } else { None };
        let found = found.and_then(|(span, url)| match link_target(&url)? {
            LinkTarget::Open(url) => Some((span, url)),
            LinkTarget::Reveal(_) => None,
        });
        self.hover = found.as_ref().map(|f| f.0);
        self.out.extend(found.map(|f| f.1.into_bytes()).unwrap_or_default());
    }

    /// Search the history, or move `step` hits; an empty query ends it.
    /// Returns the number of hits.
    pub fn find(&mut self, query: &str, step: i32) -> usize {
        if query.is_empty() {
            self.search = None;
            self.index = Index::default();
            return 0;
        }
        self.index.update(&self.term.grid, self.epoch);
        let search = self.search.get_or_insert_with(Search::default);
        if search.query != query {
            search.query = query.into();
            search.run(&self.index, None);
        } else {
            search.step(step);
        }
        let grid = &self.term.grid;
        if let Some(line) = search.current_line() {
            let top = grid.viewport_top().max(0) as usize;
            if !(top..top + grid.rows).contains(&line) {
                let back = (grid.scrollback.len() + grid.rows / 2).saturating_sub(line);
                let max = self.scroll_max();
                self.scroll.jump_to(back as f32, max);
            }
        }
        self.search.as_ref().map_or(0, |s| s.matches.len())
    }

    /// The text on the screen in reading order, for a screen reader.
    pub fn screen(&mut self) {
        let top = self.term.grid.viewport_top().max(0) as usize;
        let (rows, cols) = (self.term.grid.rows, self.term.grid.cols);
        let all = Selection { start: (top, 0), end: (top + rows - 1, cols - 1), block: false };
        self.out = selected_text(&self.term, all).trim_end().as_bytes().to_vec();
    }

    /// Where the cursor is on the canvas: left, top.
    pub fn cursor(&self) -> (f32, f32) {
        let at = &self.term.grid.screen.cursor;
        let cell = at.col.min(self.term.grid.cols - 1);
        let x = self.renderer.row_layout(at.row).map_or(cell as f32 * self.fonts.cell_w, |layout| {
            layout.drawn(layout.column_of(cell), self.fonts.cell_w).0
        });
        (self.renderer.pad_x + x, self.renderer.pad_y + at.row as f32 * self.fonts.cell_h)
    }

    pub fn picture(&self) -> (&[u32], usize, usize) {
        (&self.rgba, self.width, self.height)
    }

    pub fn out(&self) -> &[u8] {
        &self.out
    }
}

fn named(name: &str) -> Option<NamedKey> {
    macro_rules! same {
        ($($key:ident)*) => { match name { $(stringify!($key) => NamedKey::$key,)* " " => NamedKey::Space, _ => return None } };
    }
    Some(same!(Enter Backspace Tab Escape ArrowUp ArrowDown ArrowRight ArrowLeft Home End Insert Delete
        PageUp PageDown F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12))
}

/// The Latin letter or sign on a physical key, as on a US keyboard.
fn latin_key(code: &str) -> Option<String> {
    let sign = match code {
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Slash" => "/",
        "Equal" => "=",
        "Minus" => "-",
        _ => return code.strip_prefix("Key").or(code.strip_prefix("Digit")).map(str::to_ascii_lowercase),
    };
    Some(sign.into())
}

// --- the exports ---

#[derive(Default)]
struct Module {
    fonts: Vec<&'static [u8]>,
    view: Option<View>,
}

thread_local!(static MODULE: RefCell<Module> = RefCell::default());

fn with<R: Default>(run: impl FnOnce(&mut View) -> R) -> R {
    MODULE.with_borrow_mut(|m| m.view.as_mut().map(run).unwrap_or_default())
}

/// Run something that leaves its answer in the buffer; its length.
fn answer(run: impl FnOnce(&mut View)) -> usize {
    with(|v| {
        run(v);
        v.out.len()
    })
}

fn mods(bits: u32) -> Mods {
    Mods { shift: bits & 1 != 0, alt: bits & 2 != 0, ctrl: bits & 4 != 0, command: bits & 8 != 0 }
}

/// Take back a buffer handed out by [`alloc`] and filled by the caller.
///
/// # Safety
/// `ptr` and `len` must come from one call of `alloc`, and be used once.
unsafe fn taken(ptr: *mut u8, len: usize) -> Vec<u8> {
    unsafe { Vec::from_raw_parts(ptr, len, len) }
}

unsafe fn taken_text(ptr: *mut u8, len: usize) -> String {
    String::from_utf8_lossy(&unsafe { taken(ptr, len) }).into_owned()
}

/// Room for `len` bytes, which the next export given them takes back.
#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// # Safety
/// See [`taken`]; so for every export here that takes a pointer.
#[no_mangle]
pub unsafe extern "C" fn add_font(ptr: *mut u8, len: usize) {
    let bytes = unsafe { taken(ptr, len) };
    MODULE.with_borrow_mut(|m| m.fonts.push(bytes.leak()));
}

/// False when none of the fonts is a monospace one.
#[no_mangle]
pub extern "C" fn open(cols: usize, rows: usize, scrollback: usize, px: f32, scale: f32) -> bool {
    MODULE.with_borrow_mut(|m| {
        m.view = View::new(cols, rows, scrollback, px, scale, &m.fonts);
        m.view.is_some()
    })
}

#[no_mangle]
pub extern "C" fn resize(cols: usize, rows: usize, px: f32, scale: f32) {
    with(|v| v.resize(cols, rows, px, scale));
}

/// # Safety
/// See [`add_font`].
#[no_mangle]
pub unsafe extern "C" fn feed(ptr: *mut u8, len: usize) -> usize {
    let bytes = unsafe { taken(ptr, len) };
    answer(|v| v.feed(&bytes))
}

#[no_mangle]
pub extern "C" fn draw(focused: bool, cursor_on: bool, now: f64, dt: f32) -> bool {
    with(|v| v.draw(focused, cursor_on, now, dt))
}

/// # Safety
/// See [`add_font`]. The key's name and code, with a zero between them.
#[no_mangle]
pub unsafe extern "C" fn key(ptr: *mut u8, len: usize, held: u32) -> usize {
    let text = unsafe { taken_text(ptr, len) };
    let (name, code) = text.split_once('\0').unwrap_or((&text, ""));
    answer(|v| v.key(name, code, mods(held)))
}

/// # Safety
/// See [`add_font`].
#[no_mangle]
pub unsafe extern "C" fn text(ptr: *mut u8, len: usize) -> usize {
    let text = unsafe { taken_text(ptr, len) };
    answer(|v| v.text(&text))
}

/// # Safety
/// See [`add_font`].
#[no_mangle]
pub unsafe extern "C" fn paste(ptr: *mut u8, len: usize) -> usize {
    let text = unsafe { taken_text(ptr, len) };
    answer(|v| v.paste(&text))
}

#[no_mangle]
pub extern "C" fn press(x: f32, y: f32, button: u8, clicks: u32, held: u32) -> usize {
    answer(|v| v.press(x, y, button, clicks, mods(held)))
}

#[no_mangle]
pub extern "C" fn drag(x: f32, y: f32, held: u32) -> usize {
    answer(|v| v.drag(x, y, mods(held)))
}

#[no_mangle]
pub extern "C" fn release(x: f32, y: f32, held: u32) -> usize {
    answer(|v| v.release(x, y, mods(held)))
}

#[no_mangle]
pub extern "C" fn wheel(x: f32, y: f32, lines: f32, held: u32) -> usize {
    answer(|v| v.wheel(x, y, lines, mods(held)))
}

#[no_mangle]
pub extern "C" fn link(x: f32, y: f32, on: bool) -> usize {
    answer(|v| v.link(x, y, on))
}

#[no_mangle]
pub extern "C" fn selected() -> usize {
    answer(View::selected)
}

#[no_mangle]
pub extern "C" fn screen() -> usize {
    answer(View::screen)
}

#[no_mangle]
pub extern "C" fn missing() -> usize {
    answer(View::missing)
}

/// # Safety
/// See [`add_font`].
#[no_mangle]
pub unsafe extern "C" fn find(ptr: *mut u8, len: usize, step: i32) -> usize {
    let query = unsafe { taken_text(ptr, len) };
    with(|v| v.find(&query, step))
}

/// One of Alef's themes by name; false when it has none by that name.
///
/// # Safety
/// See [`add_font`].
#[no_mangle]
pub unsafe extern "C" fn theme(ptr: *mut u8, len: usize) -> bool {
    let name = unsafe { taken_text(ptr, len) };
    let Some(theme) = find_theme(&name) else { return false };
    with(|v| v.term.set_palette(Palette::from_theme(theme)));
    true
}

/// 0 finds the direction of each line, 1 is left to right, 2 right to left.
#[no_mangle]
pub extern "C" fn direction(mode: u32) {
    with(|v| {
        v.term.bidi_mode = match mode {
            1 => BidiMode::ForceLtr,
            2 => BidiMode::ForceRtl,
            _ => BidiMode::Auto,
        }
    });
}

#[no_mangle]
pub extern "C" fn title() -> usize {
    answer(|v| v.out = v.term.title.clone().into_bytes())
}

/// Text a program put on the clipboard (OSC 52), once.
#[no_mangle]
pub extern "C" fn clipboard() -> usize {
    answer(|v| v.out = v.term.clipboard_write.take().unwrap_or_default().into_bytes())
}

/// Bit 0: a program is in the middle of an update and asks not to be drawn.
/// Bit 1: it has the mouse. Bit 2: it wants to know about focus.
#[no_mangle]
pub extern "C" fn state() -> u32 {
    with(|v| {
        let has = |mode| v.term.modes.contains(mode) as u32;
        has(Modes::SYNC_OUTPUT) | (v.grabbed() as u32) << 1 | has(Modes::FOCUS_EVENTS) << 2
    })
}

/// Give up on an update that was never finished.
#[no_mangle]
pub extern "C" fn end_update() {
    with(|v| v.term.modes.remove(Modes::SYNC_OUTPUT));
}

#[no_mangle]
pub extern "C" fn out_ptr() -> *const u8 {
    with(|v| v.out.as_ptr() as usize) as *const u8
}

#[no_mangle]
pub extern "C" fn pixels() -> *const u32 {
    with(|v| v.rgba.as_ptr() as usize) as *const u32
}

/// Numbers about the last frame: 0 width, 1 height, 2 and 3 the first and past
/// the last changed row, 4 and 5 a cell's width and height, 6 and 7 the
/// cursor's left and top, 8 the baseline, 9 lines of history.
#[no_mangle]
pub extern "C" fn number(which: u32) -> f32 {
    with(|v| match which {
        0 => v.width as f32,
        1 => v.height as f32,
        2 => v.fresh.0 as f32,
        3 => v.fresh.1 as f32,
        4 => v.fonts.cell_w,
        5 => v.fonts.cell_h,
        6 => v.cursor().0,
        7 => v.cursor().1,
        8 => v.fonts.baseline,
        _ => v.term.grid.scrollback.len() as f32,
    })
}
