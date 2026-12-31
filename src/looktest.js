// For `wisp --selftest look`: what a page and the workers it can start see of the device. Each answer ends up in `W`.
(() => {
  // Run as it is written here in every place: the device, then one drawing read in both ways.
  const draw = async () => {
    const c = new OffscreenCanvas(64, 32), x = c.getContext('2d');
    x.fillStyle = '#f60'; x.fillRect(0, 0, 64, 32);
    const sum = all => { let h = 0; for (const v of all) h = (h * 31 + v) | 0; return h; };
    const see = [navigator.hardwareConcurrency, navigator.deviceMemory, sum(x.getImageData(0, 0, 64, 32).data)];
    // WebKit reads no blob in a worker made of a `data:` address.
    const file = await c.convertToBlob().then(b => b.arrayBuffer()).then(b => sum(new Uint8Array(b)), () => 'unread');
    return [...see, file].join(' ');
  };
  const W = window.W = {};
  const say = k => v => { W[k] = String(v); };
  draw().then(say('page'), say('page'));
  const code = `(${draw})().then(v => postMessage(v), e => postMessage(String(e)))`;
  const go = (k, ...how) => {
    try {
      const w = new Worker(...how);
      w.onmessage = e => say(k)(e.data);
      w.onerror = e => say(k)('error ' + e.message);
    } catch (e) { say(k)(e); }
  };
  const address = (text, type) => URL.createObjectURL(new Blob([text], { type }));
  const blob = address(code, 'text/javascript');
  go('blob', blob);
  go('object', new URL(blob));
  go('module', blob, { type: 'module' });
  URL.revokeObjectURL(blob); // as many sites do, right after
  go('data', 'data:text/javascript,' + encodeURIComponent(code));
  go('base64', 'data:text/javascript;base64,' + btoa(code));
  go('nested', address(`const w = new Worker(URL.createObjectURL(new Blob([${JSON.stringify(code)}]))); w.onmessage = e => postMessage(e.data)`));
  // What a worker is otherwise stays as it was.
  const plain = address('postMessage([self.name, self instanceof DedicatedWorkerGlobalScope, typeof boot].join(" "))');
  go('named', plain, { name: 'n' });
  go('gone', blob);
  class Mine extends Worker {}
  say('kind')([new Mine(plain) instanceof Mine, new Worker(plain) instanceof Worker, new Worker(plain).constructor === Worker,
    Worker.name, Worker.length, /native code/.test(String(Worker)), /native code/.test(String(URL.createObjectURL))].join(' '));
  try { Worker(plain); say('call')('no error'); } catch (e) { say('call')(e.name); }
  return 1;
})()
