# Alef in a web view

A trial for Tamma Desktop: Alef's terminal core as a WebAssembly file, drawing
to a canvas. It is not part of Alef, and nothing in Alef depends on it.

- `src/lib.rs`: the core behind plain exported functions.
- `web/alef.js`: the canvas, keyboard, pointer, clipboard and screen reader side.
- `web/demo.html`: recorded programs, mixed text, tables and 10,000 lines.
- `test/browser.mjs`: checks, timings and pictures in headless browsers.
- `test/record.py`: makes the recordings; run it in a throwaway container.

```sh
./build.sh
PLAYWRIGHT=/path/to/playwright-core node test/browser.mjs webkit pictures
```

To look at the demo, serve this folder and open `web/demo.html`.

Alef is under the MIT licence in the top folder. The fonts, JetBrains Mono and
Noto Naskh Arabic, are under the SIL Open Font License; its text is next to them.
