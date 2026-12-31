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

  // The commands of GM_registerMenuCommand, for wisp's Scripts panel: with no number the list, with one that command runs.
  const menus = [];
  let menuCount = 0;
  Object.defineProperty(W, '__wispMenu', { value: n => {
    if (n === undefined) return menus.slice(0, 50).map(m => [m.s, String(m.n), m.text.slice(0, 100)]);
    const m = menus.find(m => String(m.n) === n);
    if (m) safe(m.f, new MouseEvent('click'));
  } });

  const api = s => {
    // Values are kept in the page's own localStorage: for that site, in that profile, as a site keeps
    // its own. Pages cannot be trusted with another way to the disk. What does not fit there, or a
    // page that has no storage, has them in memory until it goes.
    const memory = new Map(), mark = 'wisp-script:' + s.id + ':';
    const disk = f => { try { return f(W.localStorage); } catch (e) { return undefined; } };
    const saved = k => { const t = disk(d => d.getItem(mark + k)); try { return t == null ? undefined : [JSON.parse(t)]; } catch (e) { return undefined; } };
    const held = k => (memory.has(k) ? [clone(memory.get(k))] : saved(k));
    const watchers = new Map();
    let watchId = 0;
    const changed = (k, was, now, far) => { for (const w of [...watchers.values()]) if (w.k === k) safe(w.f, k, was, now, far); };
    const GM_getValue = (k, d) => { const v = held(String(k)); return v ? v[0] : d; };
    const GM_setValue = (k, v) => {
      k = String(k);
      const was = GM_getValue(k), text = JSON.stringify(v);
      memory.delete(k);
      if (text === undefined || !disk(d => { d.setItem(mark + k, text); return true; })) memory.set(k, clone(v));
      if (JSON.stringify(was) !== text) changed(k, was, clone(v), false);
    };
    const GM_deleteValue = k => {
      k = String(k);
      const was = GM_getValue(k);
      memory.delete(k); disk(d => d.removeItem(mark + k));
      if (was !== undefined) changed(k, was, undefined, false);
    };
    const GM_listValues = () => [...new Set([...disk(d => Object.keys(d).filter(k => k.startsWith(mark)).map(k => k.slice(mark.length))) || [], ...memory.keys()])];
    const GM_getValues = want => {
      const out = {};
      if (Array.isArray(want)) { for (const k of want) { const v = held(String(k)); if (v) out[k] = v[0]; } }
      else for (const k of want ? Object.keys(want) : GM_listValues()) out[k] = GM_getValue(k, want ? want[k] : undefined);
      return out;
    };
    const GM_setValues = all => { for (const k of Object.keys(all)) GM_setValue(k, all[k]); };
    const GM_deleteValues = keys => { for (const k of keys) GM_deleteValue(k); };
    const GM_addValueChangeListener = (k, f) => {
      // From the site's other frames.
      if (!watchId) W.addEventListener('storage', e => {
        if (!e.key || !e.key.startsWith(mark)) return;
        const read = t => { try { return t == null ? undefined : JSON.parse(t); } catch (x) { return undefined; } };
        changed(e.key.slice(mark.length), read(e.oldValue), read(e.newValue), true);
      });
      watchers.set(++watchId, { k: String(k), f });
      return watchId;
    };
    const GM_removeValueChangeListener = id => { watchers.delete(id); };
    // The files of @resource, fetched when the script was installed: [name, type, base64].
    const file = name => { const f = s.res.find(f => f[0] === name); if (!f) throw new Error('there is no @resource ' + name); return f; };
    const GM_getResourceText = name => new TextDecoder().decode(Uint8Array.from(atob(file(name)[2]), c => c.charCodeAt(0)));
    const GM_getResourceURL = name => { const f = file(name); return 'data:' + f[1] + ';base64,' + f[2]; };
    const GM_addElement = (a, b, c) => {
      const [to, tag, attrs] = typeof a === 'string' ? [null, a, b] : [a, b, c];
      const n = document.createElement(tag);
      for (const k of Object.keys(attrs || {})) { if (k === 'textContent') n.textContent = attrs[k]; else n.setAttribute(k, attrs[k]); }
      if (to) to.appendChild(n); else mount(n);
      return n;
    };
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
    const GM_registerMenuCommand = (text, f, o) => {
      const id = o && typeof o === 'object' && o.id != null ? o.id : ++menu;
      const old = menus.find(m => m.s === s.id && m.id === id);
      if (old) Object.assign(old, { text: String(text), f });
      else menus.push({ s: s.id, id, n: ++menuCount, text: String(text), f });
      return id;
    };
    const GM_unregisterMenuCommand = id => { const i = menus.findIndex(m => m.s === s.id && m.id === id); if (i >= 0) menus.splice(i, 1); };
    const GM_log = (...a) => console.log('[' + s.name + ']', ...a);
    const GM_notification = (d, title) => console.info('[' + s.name + ']', typeof d === 'object' && d ? d.text : d, title || '');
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
    const GM_download = (a, b) => {
      const d = typeof a === 'string' ? { url: a, name: b } : a;
      return GM_xmlhttpRequest(Object.assign({}, d, { method: 'GET', data: null, responseType: 'blob', onload: r => {
        if (r.status < 200 || r.status > 299) return safe(d.onerror, { error: 'HTTP ' + r.status });
        const link = document.createElement('a');
        link.href = URL.createObjectURL(r.response);
        link.download = d.name || new URL(r.finalUrl).pathname.split('/').pop() || 'download';
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href), 60000);
        safe(d.onload, r);
      } }));
    };
    const info = {
      script: {
        name: s.name, namespace: s.ns, version: s.ver, description: s.desc, matches: s.matches, includes: s.includes,
        excludes: s.excludes, 'exclude-matches': s.excludeMatches, grant: s.grants, 'run-at': s.runAt, noframes: s.noframes,
        unwrap: false, resources: s.res.map(f => ({ name: f[0] })),
      },
      scriptMetaStr: s.meta, scriptHandler: 'wisp', version: 'wisp', injectInto: 'page', scriptWillUpdate: false,
    };
    const GM = {
      info,
      getValue: (k, d) => Promise.resolve(GM_getValue(k, d)),
      setValue: (k, v) => Promise.resolve(GM_setValue(k, v)),
      deleteValue: k => Promise.resolve(GM_deleteValue(k)),
      listValues: () => Promise.resolve(GM_listValues()),
      getValues: w => Promise.resolve(GM_getValues(w)),
      setValues: a => Promise.resolve(GM_setValues(a)),
      deleteValues: k => Promise.resolve(GM_deleteValues(k)),
      addValueChangeListener: GM_addValueChangeListener,
      removeValueChangeListener: GM_removeValueChangeListener,
      getResourceText: n => new Promise(ok => ok(GM_getResourceText(n))),
      getResourceUrl: n => new Promise(ok => ok(GM_getResourceURL(n))),
      addStyle: GM_addStyle,
      addElement: GM_addElement,
      download: GM_download,
      openInTab: GM_openInTab,
      setClipboard: t => copy(String(t)),
      registerMenuCommand: GM_registerMenuCommand,
      unregisterMenuCommand: GM_unregisterMenuCommand,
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
    const all = {
      unsafeWindow: W, GM_info: info, GM_addStyle, GM_getValue, GM_setValue, GM_deleteValue, GM_listValues, GM_getValues, GM_setValues,
      GM_deleteValues, GM_openInTab, GM_setClipboard, GM_registerMenuCommand, GM_unregisterMenuCommand, GM_log, GM_notification,
      GM_xmlhttpRequest, GM_addValueChangeListener, GM_removeValueChangeListener, GM_getResourceText, GM_getResourceURL, GM_addElement,
      GM_download, GM,
    };
    return NAMES.map(n => all[n]);
  };

  const run = s => {
    if (s.noframes && !isTop) return;
    try { s.fn.apply(W, api(s)); } catch (e) { console.error('[wisp] userscript "' + s.name + '" failed:', e); }
  };
  const afterParse = f => {
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', f, { once: true });
    else f();
  };
  const NAMES = [ /*NAMES*/ ]; // what a script's function takes, in order: src/userscripts.rs
  const SCRIPTS = [ /*SCRIPTS*/ ];
  for (const s of SCRIPTS) {
    if (!matches(s)) continue;
    if (s.runAt === 'document-start') run(s);
    else if (s.runAt === 'document-idle') afterParse(() => (W.requestIdleCallback ? W.requestIdleCallback(() => run(s), { timeout: 2000 }) : setTimeout(() => run(s), 0)));
    else afterParse(() => run(s));
  }
})();
