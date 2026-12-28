// The terminal in headless browsers: does typing, selecting, scrolling and
// searching work, what does a frame cost, and what does it look like.
//
//   PLAYWRIGHT=/path/to/playwright-core node test/browser.mjs [chromium|webkit] [pictures]
import { createServer } from "node:http";
import { readFile, mkdir } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const root = new URL("..", import.meta.url).pathname;
const [browserName = "chromium", pictures] = process.argv.slice(2);
const playwright = await import(pathToFileURL(join(process.env.PLAYWRIGHT, "index.mjs")).href);
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".ttf": "font/ttf" };
const server = createServer(async (request, response) => {
  const path = normalize(new URL(request.url, "http://x").pathname);
  try {
    const body = await readFile(join(root, path));
    response.writeHead(200, { "content-type": types[extname(path)] ?? "application/octet-stream" }).end(body);
  } catch {
    response.writeHead(404).end();
  }
}).listen(0, "127.0.0.1");
await new Promise((done) => server.once("listening", done));
const base = `http://127.0.0.1:${server.address().port}/web/demo.html`;
const browser = await playwright[browserName].launch({ headless: true });
if (pictures) await mkdir(pictures, { recursive: true });

async function open(scene, options = {}) {
  const context = await browser.newContext({ viewport: { width: 1100, height: 860 }, deviceScaleFactor: 1, ...options });
  const page = await context.newPage();
  page.problems = [];
  page.on("pageerror", (e) => page.problems.push(String(e)));
  page.on("console", (m) => m.type() === "error" && page.problems.push(m.text()));
  await page.goto(`${base}?scene=${scene}`);
  await page.waitForFunction(() => window.ready, null, { timeout: 15000 }).catch((e) => { throw new Error(`${page.problems} ${e}`); });
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  return page;
}
const sent = (page) => page.evaluate(() => window.sent.splice(0).join(""));
const results = [];
async function check(name, run) {
  try {
    await run();
    results.push(`ok    ${name}`);
  } catch (e) {
    results.push(`FAIL  ${name}: ${e.message.split("\n").slice(0, 12).join(" | ")}`);
    process.exitCode = 1;
  }
}

const page = await open("type");
await check("keys are sent as a terminal sends them", async () => {
  for (const [key, bytes] of [["Tab", "\t"], ["ArrowUp", "\x1b[A"], ["ArrowLeft", "\x1b[D"], ["Control+c", "\x03"], ["Escape", "\x1b"], ["Shift+Tab", "\x1b[Z"], ["Backspace", "\x7f"], ["Enter", "\r"], ["F5", "\x1b[15~"], ["PageUp", "\x1b[5~"]]) {
    await page.keyboard.press(key);
    assert.equal(await sent(page), bytes, key);
  }
});
await check("arrows change with the mode a program sets", async () => {
  await page.evaluate(() => terminal.write("\x1b[?1h"));
  await page.keyboard.press("ArrowUp");
  assert.equal(await sent(page), "\x1bOA");
  await page.evaluate(() => terminal.write("\x1b[?1l"));
});
await check("Ctrl+C works on an Arabic layout", async () => {
  await page.evaluate(() => terminal.input.dispatchEvent(new KeyboardEvent("keydown", { key: "ؤ", code: "KeyC", ctrlKey: true, bubbles: true, cancelable: true })));
  assert.equal(await sent(page), "\x03");
});
await check("English and Arabic typing arrive as text", async () => {
  await page.keyboard.type("ls ");
  await page.keyboard.insertText("مرحبا");
  assert.equal(await sent(page), "ls مرحبا");
});
await check("text from an input method is sent once, when it is done", async () => {
  await page.evaluate(() => {
    const { input } = terminal;
    const say = (type, data) => input.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
    say("compositionstart", "");
    input.value = "に";
    input.dispatchEvent(new InputEvent("input", { data: "に", isComposing: true, bubbles: true }));
    input.value = "日本";
    say("compositionend", "日本");
    input.dispatchEvent(new InputEvent("input", { data: "日本", bubbles: true }));
  });
  await page.waitForTimeout(20);
  assert.equal(await sent(page), "日本");
});
await check("paste is cleaned and bracketed", async () => {
  await page.evaluate(() => {
    terminal.write("\x1b[?2004h");
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "echo مرحبا\u202e\x1b[201~\nrm");
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", { value: clipboardData });
    terminal.input.dispatchEvent(event);
  });
  assert.equal(await sent(page), "\x1b[200~echo مرحبا[201~\rrm\x1b[201~");
});
await check("a program's question is answered", async () => {
  await page.evaluate(() => terminal.write("\x1b[c"));
  assert.match(await sent(page), /^\x1b\[\?.*c$/);
});
await check("a program that asked for the mouse gets it", async () => {
  await page.evaluate(() => terminal.write("\x1b[?2004l\x1b[?1000h\x1b[?1006h"));
  const place = await page.locator("canvas").boundingBox();
  await page.mouse.click(place.x + 10, place.y + 10);
  assert.equal(await sent(page), "\x1b[<0;1;1M\x1b[<0;1;1m");
  await page.evaluate(() => terminal.write("\x1b[?1000l"));
});
await check("a new window size reaches the program, and text wraps to it", async () => {
  await page.evaluate(() => {
    window.sizes = [];
    terminal.options.onResize = (cols, rows) => window.sizes.push([cols, rows]);
    terminal.write("\x1b[2J\x1b[H" + "x".repeat(100) + "END");
  });
  await page.setViewportSize({ width: 500, height: 600 });
  await page.waitForTimeout(200);
  const [cols, sizes, text] = await page.evaluate(() => [terminal.cols, window.sizes, terminal.screenText()]);
  assert.ok(cols < 70 && sizes.length > 0 && sizes.at(-1)[0] === cols, JSON.stringify([cols, sizes]));
  assert.ok(text.includes("END"), text);
});
await page.context().close();

const mixed = await open("mixed");
const box = await mixed.locator("canvas").boundingBox();
const cell = await mixed.evaluate(() => [terminal.wasm.number(4) / terminal.scale, terminal.wasm.number(5) / terminal.scale]);
const row = (n) => box.y + 6 + (n + 0.5) * cell[1];
await check("a dragged selection copies in the order it was written", async () => {
  await mixed.mouse.move(box.x + 6 + 34.2 * cell[0], row(2));
  await mixed.mouse.down();
  await mixed.mouse.move(box.x + 200, row(2), { steps: 5 });
  await mixed.mouse.move(box.x + 6 + 1.6 * cell[0], row(2), { steps: 5 });
  await mixed.mouse.up();
  const text = await mixed.evaluate(() => terminal.selection());
  assert.ok("افتح الملف README ثم احفظ التغييرات".includes(text) && text.length > 32, text);
  await mixed.waitForTimeout(60);
  if (pictures) await mixed.screenshot({ path: `${pictures}/selection-${browserName}.png` });
});
await check("a double click takes a word", async () => {
  await mixed.mouse.dblclick(box.x + 6 + 5 * cell[0], row(4));
  assert.equal(await mixed.evaluate(() => terminal.selection()), "word");
});
await check("the copy event gives the selection", async () => {
  const copied = await mixed.evaluate(() => {
    const clipboardData = new DataTransfer();
    const event = new Event("copy", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", { value: clipboardData });
    terminal.input.dispatchEvent(event);
    return clipboardData.getData("text/plain");
  });
  assert.equal(copied, "word");
});
await check("a link opens with the platform's key held", async () => {
  const key = await mixed.evaluate(() => (/Mac/.test(navigator.platform) ? "Meta" : "Control"));
  await sent(mixed);
  const x = await mixed.evaluate(() => {
    for (let x = 0; x < 900; x += 4) if (terminal.wasm.link(x, (6 + 8.5 * terminal.wasm.number(5) / terminal.scale) * terminal.scale, true)) return x / terminal.scale + 20;
  });
  await mixed.keyboard.down(key);
  await mixed.mouse.click(box.x + x, row(8));
  await mixed.keyboard.up(key);
  assert.equal(await sent(mixed), "open https://example.com/a");
});
await check("a screen reader gets the text as written", async () => {
  await mixed.waitForTimeout(260);
  const read = await mixed.evaluate(() => terminal.reader.textContent);
  assert.ok(read.includes("افتح الملف README ثم احفظ التغييرات"), read);
});
await check("a screen reader keeps up with steady output", async () => {
  const read = await mixed.evaluate(async () => {
    for (let i = 0; i < 40; i++) {
      terminal.write(`\r\nline ${i}`);
      await new Promise((done) => setTimeout(done, 20));
    }
    return terminal.reader.textContent;
  });
  assert.match(read, /line \d/);
});
await check("no errors in the page", async () => assert.deepEqual([...page.problems, ...mixed.problems], []));
await mixed.context().close();

const long = await open("lines");
await check("the wheel goes back through the history, and typing returns", async () => {
  const place = await long.locator("canvas").boundingBox();
  await long.mouse.move(place.x + 100, place.y + 100);
  await long.mouse.wheel(0, -4000);
  await long.waitForTimeout(900);
  const back = await long.evaluate(() => terminal.screenText());
  assert.ok(!back.includes("رقم 10000 "), "still at the end");
  if (pictures) await long.screenshot({ path: `${pictures}/history-${browserName}.png` });
  await long.keyboard.press("Enter");
  await long.waitForTimeout(60);
  assert.ok((await long.evaluate(() => terminal.screenText())).includes("رقم 10000 "));
});
await check("search finds Arabic in 10,000 lines", async () => {
  assert.equal(await long.evaluate(() => terminal.find("انتهي بنجاح")), 10_000);
  assert.equal(await long.evaluate(() => terminal.find("رقم 777 ")), 1);
  await long.waitForTimeout(60);
  assert.ok((await long.evaluate(() => terminal.screenText())).includes("رقم 777 "));
  if (pictures) await long.screenshot({ path: `${pictures}/search-${browserName}.png` });
});
await long.context().close();
console.log(results.join("\n"));

// --- what it costs ---
for (const scale of [1, 2]) {
  const page = await open("vim", { deviceScaleFactor: scale, viewport: { width: 1200, height: 1000 } });
  const cost = await page.evaluate(async () => {
    const wait = () => new Promise((done) => requestAnimationFrame(done));
    const middle = (list) => {
      const sorted = list.sort((a, b) => a - b);
      return [0.5, 0.95].map((p) => +sorted[Math.floor(sorted.length * p)].toFixed(2));
    };
    const time = (run) => { const t = performance.now(); run(); return performance.now() - t; };
    const out = { grid: `${terminal.cols}x${terminal.rows}`, picture: `${terminal.canvas.width}x${terminal.canvas.height}` };
    const still = [], moved = [], key = [];
    for (let i = 0; i < 60; i++) { still.push(time(() => terminal.draw())); if (i % 10 === 0) await wait(); }
    // Every row new: text scrolling by, as with the output of a build.
    terminal.write("\x1b[?1049l\x1b[2J\x1b[H");
    for (let i = 0; i < 60; i++) {
      terminal.write(`سطر ${i} من ${i * 7} في الملف src/file-${i}.ts تم \x1b[32mbuilt\x1b[0m in ${i} ms ${"اختبار text ".repeat(5)}\r\n`);
      moved.push(time(() => terminal.draw()));
      if (i % 10 === 0) await wait();
    }
    // From the key to the changed canvas, with the program's answer at once.
    terminal.options.onData = (bytes) => terminal.write(bytes);
    for (let i = 0; i < 60; i++) {
      key.push(time(() => {
        terminal.input.value = "سabc"[i % 4];
        terminal.input.dispatchEvent(new InputEvent("input", { bubbles: true }));
        terminal.draw();
      }));
      if (i % 10 === 0) await wait();
    }
    // The same with the browser's own pace: until the frame that shows it.
    const shown = [];
    const painted = () => new Promise((done) => requestAnimationFrame(() => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = done;
      port2.postMessage(0);
    }));
    for (let i = 0; i < 40; i++) {
      await new Promise((done) => setTimeout(done, 5 + (i * 7) % 16));
      const start = performance.now();
      terminal.input.value = "سabc"[i % 4];
      terminal.input.dispatchEvent(new InputEvent("input", { bubbles: true }));
      await painted();
      shown.push(performance.now() - start);
    }
    out["key to shown frame"] = middle(shown);
    out["nothing changed, ms (median, 95%)"] = middle(still);
    out["all rows changed"] = middle(moved);
    out["key to canvas"] = middle(key);
    const big = "سطر من ناتج البناء built packages/api/file.ts in 12 ms\r\n".repeat(10_000);
    out["10,000 lines read"] = +time(() => terminal.write(big)).toFixed(0);
    out["memory, MB"] = +(terminal.wasm.memory.buffer.byteLength / 1048576).toFixed(0);
    return out;
  });
  console.log(browserName, `scale ${scale}`, JSON.stringify(cost));
  await page.context().close();
}

if (pictures) {
  for (const scene of ["vim", "htop", "git", "mixed", "tables", "lines"]) {
    for (const [kind, options] of Object.entries({ wide: { deviceScaleFactor: 2 }, phone: { viewport: { width: 390, height: 844 }, deviceScaleFactor: 3 } })) {
      const page = await open(scene, options);
      await page.screenshot({ path: `${pictures}/${scene}-${kind}-${browserName}.png` });
      if (page.problems.length) console.log(scene, kind, page.problems);
      await page.context().close();
    }
  }
}
await browser.close();
server.close();
