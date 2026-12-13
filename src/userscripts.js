// The page side of wisp's userscripts. src/userscripts.rs builds one of these per profile page
// by putting that profile's scripts into the SCRIPTS array below. It runs in every frame of every
// page of the profile, at document start, in the page's own world (so unsafeWindow is window).
// It does nothing outside http and https pages.
(() => {
  const proto = location.protocol;
  if (proto !== 'http:' && proto !== 'https:') return;
  const W = window;
  if (Object.prototype.hasOwnProperty.call(W, '__wispUserscripts')) return;
  Object.defineProperty(W, '__wispUserscripts', { value: true });
  const isTop = (() => { try { return W.top === W; } catch (e) { return false; } })();
  const href = location.href;
  const part = {
    s: proto.slice(0, -1),
    h: location.hostname.toLowerCase(),
    p: location.port || (proto === 'https:' ? '443' : '80'),
    q: location.pathname + location.search,
  };
  const hostOk = h => h === '*' || (h.startsWith('*.') ? part.h === h.slice(2) || part.h.endsWith(h.slice(1)) : part.h === h);
  // ['m', scheme, host, port, pathRegex]: a Chrome match pattern. ['g', regex]: a glob, already
  // turned into a case-insensitive regex. ['r', source, flags]: the script's own regex.
  const test = r => {
    try {
      switch (r[0]) {
        case 'm': return (r[1] === '*' ? part.s === 'http' || part.s === 'https' : r[1] === part.s) && hostOk(r[2]) &&
                         (r[3] === '' || r[3] === '*' || r[3] === part.p) && new RegExp(r[4]).test(part.q);
        case 'g': return new RegExp(r[1], 'i').test(href);
        case 'r': return new RegExp(r[1], r[2]).test(href);
      }
    } catch (e) { /* a bad regex matches nothing */ }
    return false;
  };
  const matches = s => s.inc.some(test) && !s.exc.some(test);

  const mount = n => {
    const t = document.head || document.documentElement;
    if (t) return t.appendChild(n);
    const mo = new MutationObserver(() => {
      if (document.documentElement) { mo.disconnect(); document.documentElement.appendChild(n); }
    });
    mo.observe(document, { childList: true });
  };
  const clone = v => { try { return v === undefined ? undefined : JSON.parse(JSON.stringify(v)); } catch (e) { return v; } };
  const copy = text => {
    const old = () => {
      const t = document.createElement('textarea');
      t.value = text; t.style.cssText = 'position:fixed;opacity:0';
      document.documentElement.appendChild(t); t.select();
      try { document.execCommand('copy'); } catch (e) { /* nothing more to try */ }
      t.remove();
    };
    if (navigator.clipboard && navigator.clipboard.writeText) return navigator.clipboard.writeText(text).catch(old);
    old();
    return Promise.resolve();
  };
  const safe = (f, ...a) => { if (typeof f === 'function') { try { f(...a); } catch (e) { console.error(e); } } };

  const api = s => {
    // Values live in memory for this page only: they are gone when the page navigates or
    // reloads. Pages cannot be trusted with a way to save to the disk, so there is none.
    const store = new Map();
    const GM_getValue = (k, d) => (store.has(String(k)) ? clone(store.get(String(k))) : d);
    const GM_setValue = (k, v) => { store.set(String(k), clone(v)); };
    const GM_deleteValue = k => { store.delete(String(k)); };
    const GM_listValues = () => [...store.keys()];
    const GM_addStyle = css => { const st = document.createElement('style'); st.textContent = String(css); mount(st); return st; };
    const GM_openInTab = url => {
      // A profile is one page, so this opens in that page.
      const u = new URL(String(url), location.href);
      if (u.protocol !== 'http:' && u.protocol !== 'https:') throw new Error('GM_openInTab only opens http and https addresses');
      location.assign(u.href);
      return { closed: false, close() {}, onclose: null };
    };
    const GM_setClipboard = text => { copy(String(text)); };
    let menu = 0;
    const GM_registerMenuCommand = () => ++menu; // wisp has no script menu
    const GM_unregisterMenuCommand = () => {};
    const GM_log = (...a) => console.log('[' + s.name + ']', ...a);
    const GM_notification = (d, title) => console.info('[' + s.name + ']', typeof d === 'object' && d ? d.text : d, title || '');
    const watchers = new Map();
    let watchId = 0;
    const GM_addValueChangeListener = () => ++watchId; // changes only come from this script: not offered
    const GM_removeValueChangeListener = () => { watchers.clear(); };
    // The page's own fetch, so it goes through this profile's proxy like everything else on the page,
    // and is held to the page's rules (CORS, CSP): it cannot reach what the page itself cannot.
    const GM_xmlhttpRequest = d => {
      const ctl = new AbortController();
      let over = false, why = '';
      const end = (name, out) => { if (over) return; over = true; clearTimeout(timer); safe(d[name], out); safe(d.onloadend, out); };
      const timer = d.timeout > 0 ? setTimeout(() => { why = 'timeout'; ctl.abort(); }, d.timeout) : 0;
      try {
        const u = new URL(String(d.url), location.href);
        if (u.protocol !== 'http:' && u.protocol !== 'https:') throw new Error('only http and https addresses');
        const method = String(d.method || 'GET').toUpperCase();
        const init = { method, signal: ctl.signal, credentials: d.anonymous ? 'omit' : 'include', redirect: d.redirect || 'follow' };
        if (d.headers) { init.headers = {}; for (const k of Object.keys(d.headers)) init.headers[k] = String(d.headers[k]); }
        if (d.data != null && method !== 'GET' && method !== 'HEAD') init.body = d.data;
        fetch(u.href, init).then(async r => {
          const kind = d.responseType || '';
          let response, text;
          if (kind === 'arraybuffer') response = await r.arrayBuffer();
          else if (kind === 'blob') response = await r.blob();
          else {
            text = await r.text();
            response = text;
            if (kind === 'json') { try { response = JSON.parse(text); } catch (e) { response = null; } }
          }
          const out = {
            readyState: 4, status: r.status, statusText: r.statusText, finalUrl: r.url, context: d.context,
            responseHeaders: [...r.headers].map(([k, v]) => k + ': ' + v).join('\r\n') + '\r\n',
            response, responseText: text === undefined ? '' : text, responseXML: null,
          };
          safe(d.onreadystatechange, out);
          end('onload', out);
        }).catch(e => {
          const out = { readyState: 4, status: 0, statusText: '', error: String(e), responseText: '', finalUrl: u.href, context: d.context };
          end(why === 'timeout' ? 'ontimeout' : why === 'abort' ? 'onabort' : 'onerror', out);
        });
      } catch (e) {
        Promise.resolve().then(() => end('onerror', { readyState: 4, status: 0, error: String(e), responseText: '', context: d.context }));
      }
      return { abort() { if (!over) { why = 'abort'; ctl.abort(); } } };
    };
    const info = {
      script: {
        name: s.name, namespace: s.ns, version: s.ver, description: s.desc, matches: s.matches, includes: s.includes,
        excludes: s.excludes, 'exclude-matches': s.excludeMatches, grant: s.grants, 'run-at': s.runAt, noframes: s.noframes,
        unwrap: false, resources: [],
      },
      scriptMetaStr: s.meta, scriptHandler: 'wisp', version: 'wisp', injectInto: 'page', scriptWillUpdate: false,
    };
    const GM = {
      info,
      getValue: (k, d) => Promise.resolve(GM_getValue(k, d)),
      setValue: (k, v) => Promise.resolve(GM_setValue(k, v)),
      deleteValue: k => Promise.resolve(GM_deleteValue(k)),
      listValues: () => Promise.resolve(GM_listValues()),
      addStyle: GM_addStyle,
      openInTab: GM_openInTab,
      setClipboard: t => copy(String(t)),
      registerMenuCommand: GM_registerMenuCommand,
      notification: GM_notification,
      log: GM_log,
      xmlHttpRequest: d => {
        let h;
        const p = new Promise((ok, no) => {
          h = GM_xmlhttpRequest(Object.assign({}, d, {
            onload: r => { safe(d.onload, r); ok(r); },
            onerror: e => { safe(d.onerror, e); no(e); },
            onabort: e => { safe(d.onabort, e); no(e); },
            ontimeout: e => { safe(d.ontimeout, e); no(e); },
          }));
        });
        p.abort = () => h.abort();
        return p;
      },
    };
    return [W, info, GM_addStyle, GM_getValue, GM_setValue, GM_deleteValue, GM_listValues, GM_openInTab, GM_setClipboard,
            GM_registerMenuCommand, GM_unregisterMenuCommand, GM_log, GM_notification, GM_xmlhttpRequest,
            GM_addValueChangeListener, GM_removeValueChangeListener, GM];
  };

  const run = s => {
    if (s.noframes && !isTop) return;
    try { s.fn.apply(W, api(s)); } catch (e) { console.error('[wisp] userscript "' + s.name + '" failed:', e); }
  };
  const afterParse = f => {
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', f, { once: true });
    else f();
  };
  const SCRIPTS = [ /*SCRIPTS*/ ];
  for (const s of SCRIPTS) {
    if (!matches(s)) continue;
    if (s.runAt === 'document-start') run(s);
    else if (s.runAt === 'document-idle') afterParse(() => (W.requestIdleCallback ? W.requestIdleCallback(() => run(s), { timeout: 2000 }) : setTimeout(() => run(s), 0)));
    else afterParse(() => run(s));
  }
})();
