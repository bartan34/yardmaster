// Records docs/images/demo.gif from the real app UI (app `pnpm dev` with fixture data on
// :1420): one main window, walked through its tabs with the app's own ⌘1…⌘6 shortcuts.
// Headless Chrome over the DevTools protocol, like shots.mjs; the GIF is encoded inside
// the page (canvas decodes the PNG captures), so there is no image dependency and no
// ffmpeg. Run `pnpm --dir ../app dev` first, then `pnpm demo-gif`. Node 22+.
import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";

const CHROME =
  process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const APP = process.env.APP_URL ?? "http://localhost:1420";
const OUT = new URL("../../docs/images/demo.gif", import.meta.url);
const HELPERS = await readFile(new URL("./shot-steps.js", import.meta.url), "utf8");
const PORT = 9334;
const WIDTH = 1120;
const HEIGHT = 720;
const SCHEME = process.env.SCHEME ?? "dark";

// Tab shortcut digit, optional buttons (by their text) to press in order once the tab is up, and
// how long the frame stays on screen, in hundredths of a second.
const STEPS = [
  { key: "1", click: ["Add a health check endpoint"], delay: 260 }, // Now
  { key: "2", delay: 220 }, // Reclaim
  { key: "3", delay: 220 }, // History
  { key: "4", delay: 220 }, // Usage
  { key: "5", click: ["MCP", "Check all"], delay: 280 }, // Config, with a health check
  { key: "6", click: ["Scan now"], delay: 260 }, // Hygiene
];

const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    "--disable-gpu",
    "--hide-scrollbars",
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=/tmp/yardmaster-gif-${process.pid}`,
    "about:blank",
  ],
  { stdio: "ignore" },
);

async function waitForChrome() {
  for (let i = 0; i < 50; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/version`);
      if (res.ok) return;
    } catch {
      /* not up yet */
    }
    await sleep(100);
  }
  throw new Error("Chrome did not expose the DevTools port");
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
      }
    });
  }
  static async connect(url) {
    const ws = new WebSocket(url);
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });
    return new Cdp(ws);
  }
  send(method, params = {}) {
    const id = ++this.id;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }
  async evaluate(expression) {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? "evaluate failed");
    return result.value;
  }
}

async function openTab() {
  const target = await fetch(`http://127.0.0.1:${PORT}/json/new?about:blank`, {
    method: "PUT",
  }).then((r) => r.json());
  return Cdp.connect(target.webSocketDebuggerUrl);
}

async function pressMeta(cdp, key) {
  const base = { modifiers: 4, key, code: `Digit${key}`, windowsVirtualKeyCode: key.charCodeAt(0) };
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
}

/**
 * Runs in the page: decodes PNG frames with canvas and writes a looping GIF89a with one
 * global palette (the 255 most common colours at 15-bit precision, every other colour
 * mapped to its nearest) and LZW-compressed frames. Returns the file as base64.
 */
async function encodeGif(frames, width, height) {
  const pixels = [];
  for (const { png } of frames) {
    const blob = await (await fetch(`data:image/png;base64,${png}`)).blob();
    const bitmap = await createImageBitmap(blob);
    const canvas = new OffscreenCanvas(width, height);
    const ctx = canvas.getContext("2d");
    ctx.drawImage(bitmap, 0, 0, width, height);
    pixels.push(ctx.getImageData(0, 0, width, height).data);
  }

  const bin = (d, i) => ((d[i] >> 3) << 10) | ((d[i + 1] >> 3) << 5) | (d[i + 2] >> 3);
  const count = new Uint32Array(32768);
  const sums = new Float64Array(32768 * 3);
  for (const d of pixels) {
    for (let i = 0; i < d.length; i += 4) {
      const b = bin(d, i);
      count[b]++;
      sums[b * 3] += d[i];
      sums[b * 3 + 1] += d[i + 1];
      sums[b * 3 + 2] += d[i + 2];
    }
  }
  const used = [];
  for (let b = 0; b < 32768; b++) if (count[b]) used.push(b);
  used.sort((a, b) => count[b] - count[a]);
  const palette = used.slice(0, 256).map((b) => [
    Math.round(sums[b * 3] / count[b]),
    Math.round(sums[b * 3 + 1] / count[b]),
    Math.round(sums[b * 3 + 2] / count[b]),
  ]);
  while (palette.length < 256) palette.push([0, 0, 0]);
  const lookup = new Uint8Array(32768);
  for (const b of used) {
    const r = ((b >> 10) & 31) * 8 + 4;
    const g = ((b >> 5) & 31) * 8 + 4;
    const bl = (b & 31) * 8 + 4;
    let best = 0;
    let bestDist = Infinity;
    for (let p = 0; p < 256; p++) {
      const [pr, pg, pb] = palette[p];
      const dist = (pr - r) ** 2 * 3 + (pg - g) ** 2 * 4 + (pb - bl) ** 2 * 2;
      if (dist < bestDist) {
        bestDist = dist;
        best = p;
      }
    }
    lookup[b] = best;
  }

  const out = [];
  const byte = (v) => out.push(v & 255);
  const word = (v) => {
    byte(v);
    byte(v >> 8);
  };
  const ascii = (s) => {
    for (const c of s) byte(c.charCodeAt(0));
  };

  ascii("GIF89a");
  word(width);
  word(height);
  byte(0xf7); // global colour table, 8 bits per channel, 256 entries
  byte(0);
  byte(0);
  for (const [r, g, b] of palette) {
    byte(r);
    byte(g);
    byte(b);
  }
  byte(0x21); // NETSCAPE2.0: loop forever
  byte(0xff);
  byte(11);
  ascii("NETSCAPE2.0");
  byte(3);
  byte(1);
  word(0);
  byte(0);

  for (let f = 0; f < pixels.length; f++) {
    const d = pixels[f];
    const indices = new Uint8Array(width * height);
    for (let i = 0, j = 0; i < d.length; i += 4, j++) indices[j] = lookup[bin(d, i)];

    byte(0x21); // graphic control extension: the frame's delay
    byte(0xf9);
    byte(4);
    byte(0);
    word(frames[f].delay);
    byte(0);
    byte(0);
    byte(0x2c); // image descriptor, full frame, no local table
    word(0);
    word(0);
    word(width);
    word(height);
    byte(0);

    const minCode = 8;
    byte(minCode);
    const data = [];
    let acc = 0;
    let bits = 0;
    let size = minCode + 1;
    const emit = (code) => {
      acc |= code << bits;
      bits += size;
      while (bits >= 8) {
        data.push(acc & 255);
        acc >>>= 8;
        bits -= 8;
      }
    };
    const clear = 1 << minCode;
    const end = clear + 1;
    let dict = new Map();
    let next = end + 1;
    emit(clear);
    let prefix = indices[0];
    for (let i = 1; i < indices.length; i++) {
      const k = indices[i];
      const key = prefix * 256 + k;
      const found = dict.get(key);
      if (found !== undefined) {
        prefix = found;
        continue;
      }
      emit(prefix);
      if (next < 4096) {
        dict.set(key, next++);
        if (next > 1 << size && size < 12) size++;
      } else {
        emit(clear);
        dict = new Map();
        next = end + 1;
        size = minCode + 1;
      }
      prefix = k;
    }
    emit(prefix);
    emit(end);
    if (bits > 0) data.push(acc & 255);
    for (let i = 0; i < data.length; i += 255) {
      const chunk = data.slice(i, i + 255);
      byte(chunk.length);
      for (const v of chunk) out.push(v);
    }
    byte(0);
  }
  byte(0x3b);

  let binary = "";
  const bytes = new Uint8Array(out);
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

try {
  await waitForChrome();
  const cdp = await openTab();
  await cdp.send("Page.enable");
  await cdp.send("Emulation.setDeviceMetricsOverride", {
    width: WIDTH,
    height: HEIGHT,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await cdp.send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-color-scheme", value: SCHEME }],
  });
  await cdp.send("Page.navigate", { url: `${APP}/?window=dashboard&tab=now` });
  await sleep(2500); // first scan + skeleton settle in the mock backend

  await cdp.evaluate(HELPERS);
  const frames = [];
  for (const step of STEPS) {
    await pressMeta(cdp, step.key);
    await sleep(1200);
    for (const text of step.click ?? []) {
      await cdp.evaluate(`window.__shot.click(${JSON.stringify(text)})`);
      await sleep(3000); // the fixture check-all answers after 2.2 s
    }
    const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
    frames.push({ png: data, delay: step.delay });
    console.log(`captured ⌘${step.key}`);
  }

  const gif = await cdp.evaluate(
    `(${encodeGif.toString()})(${JSON.stringify(frames)}, ${WIDTH}, ${HEIGHT})`,
  );
  await writeFile(OUT, Buffer.from(gif, "base64"));
  console.log(`wrote ${OUT.pathname}`);
  cdp.ws.close();
} finally {
  chrome.kill();
}
