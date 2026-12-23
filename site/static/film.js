// The film behind the page: rendered frames, picked by how far the page is scrolled. Each scene is one
// file (see render/pack.py) that is shown while it streams, roughly at first and then in full. Only
// the frames near the one on screen are kept decoded, so it stays light on memory.
const SCENES = ["idle", "1", "2", "3", "4", "5", "6"];
const FPS = 24, FADE = 0.14, KEEP = 26;

const film = document.getElementById("film");
const canvas = document.getElementById("frame");
const g = canvas.getContext("2d", { alpha: false });
const sections = SCENES.map(s => document.getElementById("scene-" + s));
const caps = [...film.querySelectorAll(".cap[data-at]")].map(el => ({ el, at: el.dataset.at.split(" ").map(Number), scene: sections.indexOf(el.closest(".shot")) }));
const posts = [...document.querySelectorAll(".posts a")];
const rail = document.querySelector(".posts");
// Less motion asked for, or a connection that counts bytes: one still picture per scene.
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches || navigator.connection?.saveData === true;

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const ease = x => { x = clamp(x); return x * x * (3 - 2 * x); };

class Scene {
  constructor(set, name) {
    this.set = set; this.name = name;
    this.blobs = []; this.count = 0; this.still = null; this.started = false; this.again = 0;
  }
  async loadStill() {
    try { this.still = await createImageBitmap(await (await fetch(`/film/${this.set}-${this.name}.webp`)).blob()); } catch { /* the film may still load */ }
  }
  async load() {
    if (this.started || performance.now() < this.again) return;
    this.started = true;
    try {
      const answer = await fetch(`/film/${this.set}-${this.name}.film`);
      if (!answer.ok) throw new Error(answer.status);
      const reader = answer.body.getReader();
      let buf = new Uint8Array(1 << 21), have = 0, list = null, next = 0, at = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (have + value.length > buf.length) { const more = new Uint8Array((have + value.length) * 2); more.set(buf.subarray(0, have)); buf = more; }
        buf.set(value, have); have += value.length;
        const v = new DataView(buf.buffer);
        if (!list && have >= 8 && have >= 8 + v.getUint16(6) * 6) {
          list = Array.from({ length: v.getUint16(6) }, (_, i) => [v.getUint16(8 + i * 6), v.getUint32(10 + i * 6)]);
          at = 8 + list.length * 6; this.count = v.getUint16(4);
        }
        while (list && next < list.length && have >= at + list[next][1]) {
          const [frame, size] = list[next++];
          this.blobs[frame] = new Blob([buf.slice(at, at + size)], { type: "image/webp" });
          at += size;
        }
      }
    } catch {
      // Shown with its still until then. A scene that came in part stays as it is.
      if (!this.blobs.length) { this.started = false; this.again = performance.now() + 8000; }
    }
  }
  /** The frame nearest to t (0 to 1) that has arrived; -1 for none. */
  frame(t) {
    const want = Math.round(clamp(t) * (this.count - 1));
    for (let d = 0; d < this.count; d++) {
      if (this.blobs[want - d]) return want - d;
      if (this.blobs[want + d]) return want + d;
    }
    return -1;
  }
}

let set = "", scenes = [], cache = new Map(), busy = 0;

function choose() {
  const next = innerWidth / innerHeight < 0.8 ? "tall" : "wide";
  if (next === set) return;
  set = next;
  for (const c of cache.values()) c.bitmap?.close();
  cache = new Map();
  scenes = SCENES.map(name => new Scene(set, name));
  scenes.reduce((after, s) => after.then(() => s.loadStill()), Promise.resolve());
}

/** The decoded picture of a scene's frame, or null and decode it. */
function picture(i, f, now) {
  if (f < 0) return null;
  const key = i * 1000 + f;
  const held = cache.get(key);
  if (held) { held.used = now; return held.bitmap; }
  if (busy >= 4) return null;
  const entry = { bitmap: null, used: now }, home = cache;
  cache.set(key, entry); busy++;
  createImageBitmap(scenes[i].blobs[f]).then(b => { if (cache === home && cache.get(key) === entry) entry.bitmap = b; else b.close(); }, () => home.delete(key)).finally(() => busy--);
  return null;
}

function tidy() {
  if (cache.size <= KEEP) return;
  const old = [...cache].filter(([, c]) => c.bitmap).sort((a, b) => a[1].used - b[1].used);
  for (const [key, c] of old.slice(0, cache.size - KEEP)) { c.bitmap.close(); cache.delete(key); }
}

/** The best picture there is for scene i at t: the frame itself, else the last one shown of that scene, else its still. */
const last = [];
function best(i, t, now) {
  const s = scenes[i], f = calm ? -1 : s.frame(t), b = picture(i, f, now);
  if (b) { last[i] = { b, key: i * 1000 + f }; return b; }
  const l = last[i];
  if (l && cache.get(l.key)?.bitmap === l.b) { cache.get(l.key).used = now; return l.b; }
  return s.still;
}

function paint(b, alpha) {
  // Cover the screen; what is cut off comes mostly from the left, where the words are.
  const k = Math.max(canvas.width / b.width, canvas.height / b.height), w = b.width * k, h = b.height * k;
  g.globalAlpha = alpha;
  g.drawImage(b, (canvas.width - w) * (set === "wide" ? 0.62 : 0.5), (canvas.height - h) / 2, w, h);
}

let place = 0, was = 0, shown = "", tops = [];
function measure() {
  choose();
  const y = scrollY;
  tops = sections.map(s => { const r = s.getBoundingClientRect(); return [r.top + y, r.height]; });
  const dpr = Math.min(devicePixelRatio || 1, 2), cap = set === "wide" ? 1920 : 1080;
  const w = Math.min(Math.round(innerWidth * dpr), cap);
  canvas.width = w; canvas.height = Math.round(w * canvas.clientHeight / canvas.clientWidth);
  shown = "";
}

function where() {
  let i = tops.findLastIndex(([top]) => scrollY >= top);
  if (i < 0) i = 0;
  // The last scene ends when the page after it comes up, not a screen later.
  const [top, height] = tops[i], room = i === tops.length - 1 ? height - innerHeight : height;
  return i + clamp((scrollY - top) / room, 0, 0.9999);
}

function tick(now) {
  requestAnimationFrame(tick);
  if (document.hidden || scrollY > film.offsetTop + film.offsetHeight) return;
  const dt = Math.min(now - was, 100), goal = where();
  was = now;
  place = calm || Math.abs(goal - place) > 1.2 ? goal : place + (goal - place) * (1 - Math.exp(-dt / 95));
  const i = Math.min(Math.floor(place), SCENES.length - 1), t = place - i, ahead = goal >= place ? 1 : -1;

  if (!calm) {
    for (const j of [i, i + 1, i - 1]) scenes[j]?.load();
  }
  const at = i === 0 ? (now / 1000 * FPS / Math.max(scenes[0].count, 1) * (scenes[0].count === 36 ? 0.5 : 1)) % 1 : t;
  const a = best(i, at, now), mix = i < SCENES.length - 1 ? ease((t - (1 - FADE)) / FADE) : 0;
  const b = mix > 0 ? best(i + 1, 0, now) : null;
  const key = [i, a && (last[i]?.b === a ? last[i].key : "still"), b ? mix.toFixed(3) : 0, b && last[i + 1]?.key].join();
  if (a && key !== shown) {
    paint(a, 1);
    if (b) paint(b, mix);
    shown = key;
    canvas.classList.add("on");
  }
  // Decode what comes next in the direction of travel.
  if (!calm && scenes[i].count) for (let n = 1; n <= 5; n++) {
    const f = scenes[i].frame(at + ahead * n / scenes[i].count);
    picture(i, f, now - n);
  }
  tidy();

  for (const c of caps) {
    const [from, to] = c.at, u = place - c.scene;
    const o = Math.min(from <= 0 ? 1 : ease((u - from) / 0.09), to >= 1 ? 1 : ease((to - u) / 0.09));
    const on = u < -0.02 && c.scene > 0 ? 0 : o;
    if (c.o === on) continue;
    c.o = on;
    c.el.style.opacity = on;
    c.el.style.transform = calm ? "" : `translateY(${(u < (from + to) / 2 ? 1 : -1) * (1 - on) * 26}px)`;
    c.el.style.pointerEvents = on > 0.5 ? "" : "none";
  }
  posts.forEach((p, n) => n === i ? p.setAttribute("aria-current", "true") : p.removeAttribute("aria-current"));
  const over = scrollY > film.offsetTop + film.offsetHeight - innerHeight * 1.6;
  rail.classList.toggle("off", over);
}

measure();
place = where();
addEventListener("resize", measure);
addEventListener("load", measure);
document.fonts?.ready.then(measure);
requestAnimationFrame(tick);
