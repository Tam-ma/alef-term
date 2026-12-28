import { AlefTerminal, loadAlef } from "./alef.js";

const lines = (count) => {
  let out = "";
  for (let i = 1; i <= count; i++) {
    out += `\x1b[2m${String(i).padStart(5)}\x1b[0m  \x1b[32mok\x1b[0m  اختبار رقم ${i} انتهى بنجاح  packages/api/test-${i % 97}.ts  \x1b[33m${(i * 7) % 250} ms\x1b[0m\r\n`;
  }
  return out;
};

const MIXED = [
  "\x1b[1mمرحبا بك في الطرفية\x1b[0m",
  "",
  "افتح الملف README ثم احفظ التغييرات",
  "كتبت في vim اليوم 12 سطرا، ثم شغلت الاختبارات.",
  "The word مرحبا means hello, and شكرا means thanks.",
  "بِسْمِ اللَّهِ الرَّحْمَٰنِ الرَّحِيمِ",
  "\x1b[31mخطأ:\x1b[0m تعذر فتح الملف \x1b[4m/home/user/ملفات/صور\x1b[0m",
  "\x1b[42;30m نجح \x1b[0m ٢٠٠٤ و 2004 و 45% و -5",
  "https://example.com/a و 😀 漢字 שלום",
  "سالِ ۱۴۰۳ بود، می‌خواهم · ٹھیک ہے",
  "",
  "\x1b[32muser@host\x1b[0m:\x1b[34m~/مشروع\x1b[0m$ echo مرحبا",
].join("\r\n");

const TABLES = [
  "┌────────────┬──────────────┬────────┐",
  "│ الاسم      │ المدينة      │ العمر  │",
  "├────────────┼──────────────┼────────┤",
  "│ أحمد       │ القاهرة      │ 34     │",
  "│ Sarah      │ London       │ 29     │",
  "│ سلمى علي   │ الدار البيضاء│ 41     │",
  "└────────────┴──────────────┴────────┘",
  "",
  "صور          ملفات          notes.txt",
  "تقرير.pdf    رسالة.txt      src",
  "",
  "| الاسم | المدينة | العمر |",
  "|-------|---------|-------|",
  "| أحمد  | القاهرة | 34    |",
  "| Sarah | London  | 29    |",
].join("\r\n");

const recorded = async (name) => new Uint8Array(await (await fetch(`recordings/${name}.bin`)).arrayBuffer());
const SCENES = {
  vim: { size: [120, 40], data: () => recorded("vim") },
  htop: { size: [120, 40], data: () => recorded("htop") },
  git: { size: [120, 40], data: () => recorded("git") },
  mixed: { data: () => MIXED },
  tables: { data: () => TABLES },
  lines: { data: () => lines(10_000) },
  type: { data: () => "\x1b[32m$\x1b[0m " },
};

const mount = document.querySelector("#terminal");
const assets = await loadAlef("alef.wasm", [
  "../fonts/JetBrainsMono-Regular.ttf",
  "../fonts/JetBrainsMono-Bold.ttf",
  "../fonts/NotoNaskhArabic-Regular.ttf",
  "../fonts/NotoNaskhArabic-Bold.ttf",
]);

const query = new URLSearchParams(location.search);
let terminal;
window.sent = [];

async function show(name) {
  terminal?.dispose();
  const scene = SCENES[name];
  const data = await scene.data();
  mount.style.cssText = "";
  terminal = window.terminal = new AlefTerminal(mount, assets, {
    fontSize: Number(query.get("size")) || 14,
    onOpen: (url) => window.sent.push(`open ${url}`),
    onData(bytes) {
      const text = new TextDecoder().decode(bytes);
      window.sent.push(text);
      // No program is running here, so typing is shown as a shell would.
      if (name === "type") terminal.write(text.replaceAll("\r", "\r\n\x1b[32m$\x1b[0m ").replaceAll("\x7f", "\b \b"));
    },
  });
  if (scene.size) {
    const [cols, rows] = scene.size;
    const { scale, wasm } = terminal;
    const pad = 12;
    mount.style.width = `${(cols * wasm.number(4)) / scale + pad + 1}px`;
    mount.style.height = `${(rows * wasm.number(5)) / scale + pad + 1}px`;
    terminal.fit();
  }
  terminal.write(data);
  terminal.focus();
  for (const button of nav.querySelectorAll("button")) button.setAttribute("aria-pressed", String(button.textContent === name));
}

const nav = document.querySelector("nav");
for (const name of Object.keys(SCENES)) {
  const button = document.createElement("button");
  button.textContent = name;
  button.onclick = () => show(name);
  nav.append(button);
}
const find = document.createElement("input");
find.type = "search";
find.placeholder = "Search / بحث";
find.setAttribute("aria-label", "Search");
find.oninput = () => terminal.find(find.value);
find.onkeydown = (e) => e.key === "Enter" && terminal.find(find.value, e.shiftKey ? 1 : -1);
nav.append(find);

window.show = show;
await show(query.get("scene") ?? "mixed");
window.ready = true;
