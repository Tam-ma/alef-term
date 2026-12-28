// The browser side of the terminal: a canvas for the picture, and a hidden text
// box for typing, so that input methods, paste and screen readers work the way
// the system has them. Everything about the text itself is decided in Rust.

const utf8 = new TextEncoder();
const text = new TextDecoder();
const mac = /Mac|iPhone|iPad/.test(navigator.platform);

/** End an update a program never finished, rather than show an old frame. */
const UPDATE_LIMIT_MS = 150;
const BLINK_MS = 530;
const WHEEL_LINES = 3;

/** Compile the module and fetch the fonts once, for any number of terminals. */
export async function loadAlef(wasmUrl, fontUrls) {
  const bytes = async (url) => {
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${url}: ${response.status}`);
    return response.arrayBuffer();
  };
  const [wasm, ...fonts] = await Promise.all([wasmUrl, ...fontUrls].map(bytes));
  return { module: await WebAssembly.compile(wasm), fonts: fonts.map((f) => new Uint8Array(f)) };
}

export class AlefTerminal {
  /**
   * @param {HTMLElement} mount  the terminal fills it
   * @param assets               from loadAlef
   * @param options              onData(bytes), onResize(cols, rows), onOpen(url),
   *                             fontSize, theme, scrollback, label
   */
  constructor(mount, assets, options = {}) {
    this.mount = mount;
    this.options = { fontSize: 14, scrollback: 10_000, theme: "", label: "Terminal", ...options };
    this.wasm = new WebAssembly.Instance(assets.module, {}).exports;
    for (const font of assets.fonts) this.wasm.add_font(...this.#give(font));
    this.scale = window.devicePixelRatio || 1;
    if (!this.wasm.open(80, 24, this.options.scrollback, this.options.fontSize, this.scale)) {
      throw new Error("no usable monospace font");
    }
    if (this.options.theme) this.setTheme(this.options.theme);
    this.cols = 80;
    this.rows = 24;
    this.focused = false;
    this.blinkOn = true;
    this.last = performance.now();
    this.composing = false;
    this.abort = new AbortController();
    this.#build();
    this.#listen();
    this.observer = new ResizeObserver(() => this.fit());
    this.observer.observe(mount);
    this.blink = setInterval(() => {
      if (!this.focused) return;
      this.blinkOn = !this.blinkOn;
      this.redraw();
    }, BLINK_MS);
    this.fit();
  }

  dispose() {
    this.abort.abort();
    this.observer.disconnect();
    clearInterval(this.blink);
    clearTimeout(this.reading);
    cancelAnimationFrame(this.frame);
    this.root.remove();
    this.wasm = null;
  }

  /** Output of the program. */
  write(data) {
    const bytes = typeof data === "string" ? utf8.encode(data) : data;
    this.#send(this.wasm.feed(...this.#give(bytes)));
    if (this.options.onCopy) {
      const copied = this.#read(this.wasm.clipboard());
      if (copied) this.options.onCopy(copied);
    }
    this.redraw();
  }

  /** Fit the grid to the element. */
  fit() {
    const scale = window.devicePixelRatio || 1;
    const { clientWidth, clientHeight } = this.mount;
    if (!clientWidth || !clientHeight) return;
    if (scale !== this.scale) {
      this.scale = scale;
      this.wasm.resize(this.cols, this.rows, this.options.fontSize, scale);
    }
    const [cellW, cellH] = [this.wasm.number(4), this.wasm.number(5)];
    const padX = this.wasm.number(0) - this.cols * cellW;
    const cols = Math.max(2, Math.floor((clientWidth * scale - padX) / cellW));
    const rows = Math.max(1, Math.floor((clientHeight * scale - padX) / cellH));
    this.resize(cols, rows);
  }

  resize(cols, rows) {
    const changed = cols !== this.cols || rows !== this.rows;
    this.cols = cols;
    this.rows = rows;
    this.wasm.resize(cols, rows, this.options.fontSize, this.scale);
    this.canvas.width = this.wasm.number(0);
    this.canvas.height = this.wasm.number(1);
    this.canvas.style.width = `${this.canvas.width / this.scale}px`;
    this.canvas.style.height = `${this.canvas.height / this.scale}px`;
    if (changed) this.options.onResize?.(cols, rows);
    this.draw();
  }

  setFontSize(size) {
    this.options.fontSize = size;
    this.wasm.resize(this.cols, this.rows, size, this.scale);
    this.fit();
  }

  setTheme(name) {
    const known = this.wasm.theme(...this.#give(utf8.encode(name)));
    this.redraw();
    return Boolean(known);
  }

  /** "auto", "ltr" or "rtl". */
  setDirection(direction) {
    this.wasm.direction({ ltr: 1, rtl: 2 }[direction] ?? 0);
    this.redraw();
  }

  selection() {
    return this.#read(this.wasm.selected());
  }

  screenText() {
    return this.#read(this.wasm.screen());
  }

  /** The number of hits. Call again with a step to go to another. */
  find(query, step = -1) {
    const hits = this.wasm.find(...this.#give(utf8.encode(query)), step);
    this.redraw();
    return hits;
  }

  paste(value) {
    this.#send(this.wasm.paste(...this.#give(utf8.encode(value))));
    this.redraw();
  }

  focus() {
    this.input.focus({ preventScroll: true });
  }

  redraw() {
    this.frame ??= requestAnimationFrame(() => {
      this.frame = undefined;
      this.draw();
    });
  }

  /** Draw now. Returns what it cost, in milliseconds, for measuring. */
  draw() {
    const start = performance.now();
    if (this.wasm.state() & 1) {
      // The program is halfway through an update.
      this.updating ??= start;
      if (start - this.updating < UPDATE_LIMIT_MS) return this.redraw();
      this.wasm.end_update();
    }
    this.updating = undefined;
    const more = this.wasm.draw(this.focused, this.blinkOn || !this.focused, start, start - this.last);
    this.last = start;
    const drawn = performance.now();
    this.#present();
    const end = performance.now();
    if (more) this.redraw();
    this.#place();
    this.#describe();
    return { draw: drawn - start, present: end - drawn, rows: this.wasm.number(3) - this.wasm.number(2) };
  }

  #present() {
    const [width, height, from, to] = [0, 1, 2, 3].map((n) => this.wasm.number(n));
    if (from === to) return;
    const pixels = new Uint8ClampedArray(this.wasm.memory.buffer, this.wasm.pixels(), width * height * 4);
    const image = new ImageData(pixels, width, height);
    this.context.putImageData(image, 0, 0, 0, from, width, to - from);
    this.#fillIn(pixels, width, from, to);
  }

  /** Draw what the terminal's own fonts lack with the ones on this computer. */
  #fillIn(pixels, width, from, to) {
    const missing = JSON.parse(this.#read(this.wasm.missing()));
    const [cellH, baseline] = [this.wasm.number(5), this.wasm.number(8)];
    const c = this.context;
    c.font = `${this.options.fontSize * this.scale}px "Symbols Nerd Font Mono", Menlo, Consolas, "Noto Sans Mono", monospace`;
    c.textBaseline = "alphabetic";
    for (const [x, y, w, ink, value] of missing) {
      if (y + cellH <= from || y >= to || y < 0) continue;
      // The colour behind it is what its own corner has.
      const at = (Math.min(y, this.canvas.height - 1) * width + Math.round(x)) * 4;
      c.fillStyle = `rgb(${pixels[at]} ${pixels[at + 1]} ${pixels[at + 2]})`;
      c.fillRect(x, y, w, cellH);
      c.fillStyle = `#${ink.toString(16).padStart(6, "0")}`;
      c.fillText(value, x, y + baseline, w);
    }
  }

  /** Keep the text box on the cursor, where input methods show their list. */
  #place() {
    const [x, y] = [this.wasm.number(6) / this.scale, this.wasm.number(7) / this.scale];
    this.input.style.transform = `translate(${x}px, ${y}px)`;
  }

  /** The screen as text, for screen readers, a few times a second at most. */
  #describe() {
    // Not put off by later frames, or steady output would never be read.
    this.reading ??= setTimeout(() => {
      this.reading = undefined;
      const now = this.screenText();
      if (now !== this.reader.textContent) this.reader.textContent = now;
    }, 200);
  }

  #build() {
    const make = (tag, style, parent) => {
      const element = document.createElement(tag);
      element.style.cssText = style;
      parent.append(element);
      return element;
    };
    this.root = make("div", "position:relative;width:100%;height:100%;overflow:hidden;cursor:text", this.mount);
    this.canvas = make("canvas", "display:block;touch-action:none", this.root);
    this.canvas.setAttribute("aria-hidden", "true");
    this.context = this.canvas.getContext("2d", { alpha: false });
    this.input = make(
      "textarea",
      "position:absolute;left:0;top:0;width:1px;height:1.4em;padding:0;border:0;margin:0;resize:none;outline:0;" +
        `overflow:hidden;white-space:pre;opacity:0;pointer-events:none;font:${this.options.fontSize}px monospace`,
      this.root,
    );
    for (const [name, value] of Object.entries({
      "aria-label": this.options.label, autocapitalize: "off", autocomplete: "off", autocorrect: "off", spellcheck: "false",
    })) this.input.setAttribute(name, value);
    this.reader = make(
      "pre",
      "position:absolute;width:1px;height:1px;margin:0;overflow:hidden;clip-path:inset(50%);unicode-bidi:plaintext",
      this.root,
    );
    this.reader.setAttribute("role", "document");
    this.reader.setAttribute("aria-label", `${this.options.label} text`);
  }

  #listen() {
    const on = (target, type, run, extra) =>
      target.addEventListener(type, run, { signal: this.abort.signal, ...extra });
    const { input, canvas } = this;

    on(input, "focus", () => this.#focus(true));
    on(input, "blur", () => this.#focus(false));
    on(input, "keydown", (e) => this.#key(e));
    on(input, "input", (e) => {
      if (e.isComposing || this.composing) return;
      this.#typed(input.value);
      input.value = "";
    });
    // Text being composed is shown in the box itself, over the cursor.
    on(input, "compositionstart", () => {
      this.composing = true;
      Object.assign(input.style, { opacity: 1, width: "auto", minWidth: "12em", background: "Canvas", color: "CanvasText" });
    });
    on(input, "compositionend", () => {
      this.composing = false;
      Object.assign(input.style, { opacity: 0, width: "1px", minWidth: "" });
      // The input event with the final text may come before or after this one.
      queueMicrotask(() => {
        this.#typed(input.value);
        input.value = "";
      });
    });
    on(input, "paste", (e) => {
      e.preventDefault();
      this.paste(e.clipboardData.getData("text/plain"));
    });
    on(input, "copy", (e) => {
      const chosen = this.selection();
      if (!chosen) return;
      e.preventDefault();
      e.clipboardData.setData("text/plain", chosen);
    });

    const at = (e) => {
      const box = canvas.getBoundingClientRect();
      return [(e.clientX - box.left) * this.scale, (e.clientY - box.top) * this.scale];
    };
    on(canvas, "pointerdown", (e) => {
      e.preventDefault();
      this.focus();
      canvas.setPointerCapture(e.pointerId);
      const url = this.#link(e, at(e));
      if (url && e.button === 0) {
        this.opened = true;
        return this.options.onOpen?.(url);
      }
      const near = this.click && e.timeStamp - this.click.time < 500 && Math.hypot(e.clientX - this.click.x, e.clientY - this.click.y) < 5;
      const count = near ? (this.click.count % 3) + 1 : 1;
      this.click = { time: e.timeStamp, x: e.clientX, y: e.clientY, count };
      this.#send(this.wasm.press(...at(e), e.button, count, held(e)));
      this.redraw();
    });
    on(canvas, "pointermove", (e) => {
      canvas.style.cursor = this.#link(e, at(e)) ? "pointer" : "";
      this.#send(this.wasm.drag(...at(e), held(e)));
      if (e.buttons) this.redraw();
    });
    on(canvas, "pointerup", (e) => {
      if (this.opened) return void (this.opened = false);
      this.#send(this.wasm.release(...at(e), held(e)));
      this.redraw();
    });
    on(canvas, "contextmenu", (e) => this.wasm.state() & 2 && e.preventDefault());
    on(
      canvas,
      "wheel",
      (e) => {
        e.preventDefault();
        const cell = this.wasm.number(5) / this.scale;
        const lines = e.deltaMode === 1 ? e.deltaY * WHEEL_LINES : e.deltaMode === 2 ? e.deltaY * this.rows : e.deltaY / cell;
        this.#send(this.wasm.wheel(...at(e), -lines, held(e)));
        this.redraw();
      },
      { passive: false },
    );
  }

  #key(e) {
    if (e.isComposing || this.composing || e.keyCode === 229) return;
    const command = mac ? e.metaKey : e.ctrlKey && e.shiftKey;
    if (command) {
      // The browser's own copy and paste, or the app's shortcuts.
      if (!mac && e.code === "KeyC") {
        e.preventDefault();
        document.execCommand("copy");
      }
      return;
    }
    const one = [...e.key].length === 1;
    // Option types letters on a Mac, as AltGr does elsewhere.
    const typing = one && !e.ctrlKey && (mac || !e.altKey || e.getModifierState("AltGraph"));
    if (typing) return;
    const length = this.wasm.key(...this.#give(utf8.encode(`${e.key}\0${e.code}`)), held(e));
    if (!length) return;
    e.preventDefault();
    this.#send(length);
    this.blinkOn = true;
    this.redraw();
  }

  #typed(value) {
    if (!value) return;
    this.#send(this.wasm.text(...this.#give(utf8.encode(value))));
    this.blinkOn = true;
    this.redraw();
  }

  #focus(focused) {
    this.focused = focused;
    this.blinkOn = true;
    if (this.wasm.state() & 4) this.options.onData?.(utf8.encode(focused ? "\x1b[I" : "\x1b[O"));
    this.redraw();
  }

  #link(e, at) {
    const on = mac ? e.metaKey : e.ctrlKey;
    if (!on && !this.linked) return "";
    this.linked = on;
    this.redraw();
    return this.#read(this.wasm.link(...at, on));
  }

  /** Copy bytes in, as the pointer and length an export takes. */
  #give(bytes) {
    const at = this.wasm.alloc(bytes.length);
    new Uint8Array(this.wasm.memory.buffer, at, bytes.length).set(bytes);
    return [at, bytes.length];
  }

  #bytes(length) {
    return new Uint8Array(this.wasm.memory.buffer, this.wasm.out_ptr(), length).slice();
  }

  #read(length) {
    return length ? text.decode(this.#bytes(length)) : "";
  }

  #send(length) {
    if (length) this.options.onData?.(this.#bytes(length));
  }
}

function held(e) {
  return (e.shiftKey ? 1 : 0) | (e.altKey ? 2 : 0) | (e.ctrlKey ? 4 : 0) | (e.metaKey ? 8 : 0);
}
