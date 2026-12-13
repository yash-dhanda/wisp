// Pull to refresh, the way Chrome does it, for pages in a profile. WebView2 has none of its own.
// Runs in the top frame only. Two ways in:
//   touch screen: a downward drag that starts with the page at the top follows the finger with a
//     round arrow; letting go past 90 px reloads.
//   precision touchpad or mouse wheel: scrolling up while already at the top, enough of it within
//     600 ms (a flick on a touchpad, five notches of a wheel), reloads.
// It stands down while anything under the pointer can still scroll up, in inputs and editable
// areas, while pinch-zoomed, in full screen, and when the page set overscroll-behavior.
// The arrow lives in a closed shadow root, so the page cannot style or read it, and is removed
// when done. wisp's setting turns it off through window.__wispPull(false).
(() => {
  const W = window;
  let top = false;
  try { top = W.top === W; } catch (e) { /* cross-origin parent: not the top */ }
  if (!top || Object.prototype.hasOwnProperty.call(W, '__wispPull')) return;
  let enabled = true;
  Object.defineProperty(W, '__wispPull', { value: on => { enabled = !!on; if (!enabled) stop(); } });

  const TOUCH_AT = 90;       // px of drag that arms a reload on release
  const WHEEL_TOUCHPAD = 260; // accumulated px of upward wheel delta
  const WHEEL_NOTCHED = 500;  // a mouse wheel notch is 100 px: five of them
  const WINDOW_MS = 600;
  const QUIET_MS = 300;       // at the top this long before an upward scroll counts

  const root = () => document.scrollingElement || document.documentElement;
  const editable = el => {
    for (let n = el; n && n.nodeType === 1; n = n.parentNode || n.host) {
      const t = n.tagName;
      if (t === 'INPUT' || t === 'TEXTAREA' || t === 'SELECT' || n.isContentEditable) return true;
    }
    return false;
  };
  // True when the page, or any scroller from `el` up, could still scroll up or has asked not to chain.
  const blocked = el => {
    const r = root();
    if (!r || r.scrollTop > 0 || W.scrollY > 0) return true;
    for (let n = el; n && n.nodeType === 1; n = n.parentNode || n.host) {
      if (n === document.documentElement || n === document.body) {
        const s = getComputedStyle(n);
        if (s.overscrollBehaviorY === 'contain' || s.overscrollBehaviorY === 'none') return true;
        continue;
      }
      const s = getComputedStyle(n);
      if (s.overscrollBehaviorY === 'contain' || s.overscrollBehaviorY === 'none') return true;
      if (/(auto|scroll|overlay)/.test(s.overflowY) && n.scrollHeight > n.clientHeight + 1 && n.scrollTop > 0) return true;
    }
    return false;
  };
  const zoomed = () => !!W.visualViewport && Math.abs(W.visualViewport.scale - 1) > 0.01;
  const usable = el => enabled && !document.fullscreenElement && !zoomed() && !editable(el);

  // ---- the arrow
  let host = null, ring = null, arrow = null, spinning = false;
  const show = () => {
    if (host) return;
    host = document.createElement('div');
    for (const [k, v] of Object.entries({ all: 'initial', position: 'fixed', top: '0', left: '50%', width: '0', height: '0', 'z-index': '2147483647', 'pointer-events': 'none' })) {
      host.style.setProperty(k, v, 'important');
    }
    const shadow = host.attachShadow({ mode: 'closed' });
    shadow.innerHTML =
      '<style>' +
      ':host{all:initial}' +
      '.r{position:absolute;left:-20px;top:-44px;width:40px;height:40px;border-radius:50%;background:#fff;color:#1b1b1b;' +
      'box-shadow:0 1px 6px rgba(0,0,0,.35);display:grid;place-items:center;opacity:0}' +
      '@media (prefers-color-scheme:dark){.r{background:#2b2b2b;color:#fff}}' +
      'svg{width:22px;height:22px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round;stroke-linejoin:round}' +
      '.spin svg{animation:s .8s linear infinite}@keyframes s{to{transform:rotate(360deg)}}' +
      '@media (prefers-reduced-motion:reduce){.spin svg{animation:none}}' +
      '</style><div class="r"><svg viewBox="0 0 24 24"><path d="M12 5v13M6 12l6 6 6-6"/></svg></div>';
    ring = shadow.querySelector('.r');
    arrow = shadow.querySelector('svg');
    (document.documentElement || document).appendChild(host);
  };
  const stop = () => {
    spinning = false;
    if (host) { host.remove(); host = ring = arrow = null; }
  };
  // `p` is 0 to 1 and more: how far along to a reload.
  const draw = (p, lift) => {
    show();
    ring.style.transition = 'none';
    ring.style.opacity = String(Math.min(1, p * 1.4));
    ring.style.transform = 'translateY(' + Math.min(lift, 90) + 'px)';
    arrow.style.transform = 'rotate(' + Math.min(p, 1) * 180 + 'deg)';
  };
  const settle = () => {
    if (!ring) return;
    ring.style.transition = 'transform .18s, opacity .18s';
    ring.style.transform = 'translateY(0)';
    ring.style.opacity = '0';
    const h = host;
    setTimeout(() => { if (host === h) stop(); }, 220);
  };
  const reload = () => {
    show();
    spinning = true;
    ring.classList.add('spin');
    ring.style.transition = 'none';
    ring.style.opacity = '1';
    ring.style.transform = 'translateY(' + 70 + 'px)';
    arrow.style.transform = 'none';
    setTimeout(() => location.reload(), 60);
  };

  // ---- touch
  let t = null; // { id, x, y, dy, live }
  document.addEventListener('touchstart', e => {
    t = null;
    if (spinning || e.touches.length !== 1) return stop2();
    const el = e.target;
    if (!usable(el) || blocked(el)) return;
    t = { x: e.touches[0].clientX, y: e.touches[0].clientY, dy: 0, live: false };
  }, { passive: true, capture: true });
  const stop2 = () => { if (t && t.live) settle(); t = null; };
  document.addEventListener('touchmove', e => {
    if (!t) return;
    if (e.touches.length !== 1 || !enabled || zoomed() || document.fullscreenElement) return stop2();
    const dy = e.touches[0].clientY - t.y, dx = e.touches[0].clientX - t.x;
    if (!t.live) {
      // Not a pull: up, sideways, or the page scrolled in the meantime.
      if (dy < -6 || (Math.abs(dx) > Math.abs(dy) && Math.abs(dx) > 8) || root().scrollTop > 0) { t = null; return; }
      if (dy < 10) return;
      t.live = true;
    }
    if (root().scrollTop > 0) return stop2();
    t.dy = Math.max(0, dy);
    if (e.cancelable) e.preventDefault();
    draw(t.dy / TOUCH_AT, t.dy * 0.5);
  }, { passive: false, capture: true });
  const finish = go => () => {
    const s = t; t = null;
    if (!s || !s.live) return;
    if (go && s.dy >= TOUCH_AT && enabled) reload(); else settle();
  };
  document.addEventListener('touchend', finish(true), { passive: true, capture: true });
  document.addEventListener('touchcancel', finish(false), { passive: true, capture: true });

  // ---- wheel and touchpad
  let burst = null;       // { acc, since, last, valid }
  let notTop = 0;         // last time something was seen scrolled away from the top
  let idle = 0;
  addEventListener('scroll', e => {
    const el = e.target === document ? root() : e.target;
    if (el && el.scrollTop > 0) notTop = performance.now();
  }, { capture: true, passive: true });
  document.addEventListener('wheel', e => {
    if (spinning) return;
    const now = performance.now();
    if (e.ctrlKey || (e.deltaY === 0 && e.deltaX === 0)) { burst = null; return; } // pinch zoom on a touchpad arrives as ctrl+wheel
    if (!usable(e.target) || blocked(e.target)) { notTop = now; burst = null; return; }
    if (!burst || now - burst.last > 120) {
      // A new gesture. It counts only if it began at the top, not as the tail of a scroll that got there.
      burst = { acc: 0, since: now, last: now, valid: now - notTop > QUIET_MS && e.deltaY < 0, notched: false };
    }
    burst.last = now;
    if (!burst.valid) return;
    if (e.deltaY >= 0) { burst = null; settle(); return; }
    if (now - burst.since > WINDOW_MS) { burst.acc = 0; burst.since = now; }
    const px = e.deltaMode === 1 ? -e.deltaY * 16 : e.deltaMode === 2 ? -e.deltaY * innerHeight : -e.deltaY;
    burst.notched = burst.notched || e.deltaMode !== 0 || (Number.isInteger(e.deltaY) && Math.abs(e.deltaY) % 100 === 0 && e.wheelDeltaY !== undefined && Math.abs(e.wheelDeltaY) % 120 === 0);
    burst.acc += px;
    const need = burst.notched ? WHEEL_NOTCHED : WHEEL_TOUCHPAD;
    if (burst.acc >= need) { burst = null; reload(); return; }
    draw(burst.acc / need, burst.acc / need * 60);
    clearTimeout(idle);
    idle = setTimeout(() => { burst = null; settle(); }, WINDOW_MS);
  }, { passive: true, capture: true });
})();
