package app.wisp

/**
 * Every profile looks like a different device and browser to the sites it visits. Port of src/fingerprint.rs:
 * the same trait tables, the same derivation from the seed and the same script, so one seed gives the
 * same values on every platform. Phones keep their own screen (DESK=false).
 */
object Fingerprint {
    const val SEED_BYTES = 16

    private val SCREENS = arrayOf(
        1366 to 768, 1440 to 900, 1512 to 982, 1536 to 864, 1680 to 1050, 1728 to 1117, 1920 to 1080, 2560 to 1440,
    )
    private val CORES = intArrayOf(4, 6, 8, 10, 12, 16)
    private val MEMORY = intArrayOf(4, 8, 8)

    data class Traits(val cores: Int, val memory: Int, val screen: Pair<Int, Int>)

    /** The four little-endian u32 words of the seed, as non-negative Longs (JVM ints are signed). */
    fun words(seed: ByteArray): LongArray {
        require(seed.size == SEED_BYTES) { "A seed is $SEED_BYTES bytes." }
        return LongArray(4) { i ->
            var w = 0L
            for (j in 3 downTo 0) w = (w shl 8) or (seed[4 * i + j].toLong() and 0xff)
            w
        }
    }

    fun traits(seed: ByteArray): Traits {
        val w = words(seed)
        return Traits(
            cores = CORES[((w[0] shr 8) % CORES.size).toInt()],
            memory = MEMORY[((w[1] shr 8) % MEMORY.size).toInt()],
            screen = SCREENS[((w[2] shr 8) % SCREENS.size).toInt()],
        )
    }

    /** The script, to run in every page and frame before the page's own scripts. `desktop` is false on phones. */
    fun script(seed: ByteArray, desktop: Boolean): String {
        val w = words(seed)
        val t = traits(seed)
        return "(function boot(window,Navigator){const S=[${w[0]},${w[1]},${w[2]},${w[3]}],HC=${t.cores},DM=${t.memory},DESK=$desktop," +
            "SW=${t.screen.first},SH=${t.screen.second};$BODY$WORKERS})(self,self.Navigator||self.WorkerNavigator);"
    }

    /** Identical to BODY in src/fingerprint.rs (FingerprintTest checks that when the repo is there). */
    internal val BODY = """
const h=i=>{let x=(S[0]^Math.imul(i+1,0x9e3779b1))>>>0;x^=x>>>15;x=Math.imul(x,0x85ebca6b)>>>0;x^=x>>>13;x=Math.imul(x,S[1]|1)>>>0;x^=x>>>16;return x>>>0};
const ts=Function.prototype.toString,fake=new WeakMap();
const mask=(f,orig)=>{try{fake.set(f,ts.call(orig))}catch(e){}return f};
try{const t=function toString(){return fake.has(this)?fake.get(this):ts.call(this)};fake.set(t,'function toString() { [native code] }');Function.prototype.toString=t}catch(e){}
const def=(o,k,v)=>{try{Object.defineProperty(o,k,{get:mask(()=>v,Object.getOwnPropertyDescriptor(Navigator.prototype,'language').get),configurable:true,enumerable:true})}catch(e){}};
const wrap=(o,k,mk)=>{try{const orig=o[k];if(typeof orig!=='function')return;o[k]=mask(mk(orig),orig)}catch(e){}};
def(Navigator.prototype,'hardwareConcurrency',HC);
def(Navigator.prototype,'deviceMemory',DM);
try{delete Navigator.prototype.getBattery}catch(e){}
if(DESK&&typeof Screen!=='undefined'){
  for(const [k,v] of [['width',SW],['height',SH],['availWidth',SW],['availHeight',SH-40],['colorDepth',24],['pixelDepth',24]])def(Screen.prototype,k,v);
}
const noisy=d=>{for(let i=0;i<d.length;i+=4){const v=h(i>>2);if((v&7)===0)d[i+(v>>>3)%3]^=1}};
const C2=typeof CanvasRenderingContext2D!=='undefined'?CanvasRenderingContext2D.prototype:null;
const origGet=C2&&C2.getImageData;
if(C2){
  wrap(C2,'getImageData',o=>function(){const d=o.apply(this,arguments);try{noisy(d.data)}catch(e){}return d});
  const copy=c=>{if(!c.width||!c.height)return c;const k=document.createElement('canvas');k.width=c.width;k.height=c.height;const x=k.getContext('2d');x.drawImage(c,0,0);const d=origGet.call(x,0,0,k.width,k.height);noisy(d.data);x.putImageData(d,0,0);return k};
  wrap(HTMLCanvasElement.prototype,'toDataURL',o=>function(){let c=this;try{c=copy(this)}catch(e){}return o.apply(c,arguments)});
  wrap(HTMLCanvasElement.prototype,'toBlob',o=>function(){let c=this;try{c=copy(this)}catch(e){}return o.apply(c,arguments)});
}
for(const n of ['WebGLRenderingContext','WebGL2RenderingContext']){
  const P=window[n]&&window[n].prototype;if(!P)continue;
  wrap(P,'readPixels',o=>function(){const r=o.apply(this,arguments);const p=arguments[6];try{if(p&&p.BYTES_PER_ELEMENT===1)noisy(p)}catch(e){}return r});
}
if(window.AudioBuffer){
  const seen=new WeakSet();
  wrap(AudioBuffer.prototype,'getChannelData',o=>function(){const a=o.apply(this,arguments);if(!seen.has(a)){seen.add(a);for(let i=0;i<a.length;i+=64)a[i]+=((h(i)&1)?1:-1)*1e-7}return a});
}
if(window.AnalyserNode){
  wrap(AnalyserNode.prototype,'getFloatFrequencyData',o=>function(a){const r=o.apply(this,arguments);for(let i=0;i<a.length;i++)a[i]+=((h(i)&1)?1:-1)*1e-4;return r});
}
"""

    /**
     * A canvas that is not on the page, and workers, which WebView lets no app put a script into: one made of a `blob:` or
     * `data:` address gets the whole script in front of its own. One loaded from the site still sees the real core count.
     * Identical to WORKERS in src/fingerprint.rs (FingerprintTest checks).
     */
    internal val WORKERS = """
const O2=self.OffscreenCanvasRenderingContext2D&&OffscreenCanvasRenderingContext2D.prototype;
if(O2){
  const read=O2.getImageData,dots=d=>{if(d.data.BYTES_PER_ELEMENT===1)noisy(d.data);return d};
  wrap(O2,'getImageData',o=>function(){return dots(o.apply(this,arguments))});
  wrap(OffscreenCanvas.prototype,'convertToBlob',o=>function(){let c=this;try{const k=new OffscreenCanvas(c.width,c.height),x=k.getContext('2d');x.drawImage(c,0,0);x.putImageData(dots(read.call(x,0,0,k.width,k.height)),0,0);c=k}catch(e){}return o.apply(c,arguments)});
}
const front='('+ts.call(boot)+')(self,self.Navigator||self.WorkerNavigator);\n';
// Address: {b: what is in it, u: the address of the same with this in front}. WebKit can still start a worker from
// an address that was just revoked, so `u` stays known.
const blobs=new Map(),create=URL.createObjectURL,revoke=URL.revokeObjectURL;
if(create&&self.Blob){
  wrap(URL,'createObjectURL',o=>function(b){const u=o.apply(this,arguments);if(b instanceof Blob)blobs.set(u,{b});return u});
  wrap(URL,'revokeObjectURL',o=>function(u){const k=String(u),m=blobs.get(k);if(m){if(m.u){m.b=0;revoke.call(URL,m.u)}else blobs.delete(k)}return o.apply(this,arguments)});
}
const fronted=a=>{try{
  if(typeof a!=='string'&&!(a instanceof URL))return a;
  const u=String(a),m=blobs.get(u);
  if(m)return m.u||(m.u=create.call(URL,new Blob([front,m.b],{type:m.b.type})));
  const d=/^data:([^,]*?)(;base64)?,([^]*)${'$'}/i.exec(u);
  if(d)return 'data:'+d[1]+(d[2]?';base64,'+btoa(front+atob(decodeURIComponent(d[3]))):','+encodeURIComponent(front)+d[3]);
}catch(e){}return a};
for(const n of ['Worker','SharedWorker']){
  const W=self[n];if(typeof W!=='function')continue;
  const P=new Proxy(W,{construct:(t,a,as)=>Reflect.construct(t,a.length?[fronted(a[0]),...a.slice(1)]:a,as)});
  fake.set(P,ts.call(W));
  try{Object.defineProperty(self,n,{value:P,writable:true,configurable:true});W.prototype.constructor=P}catch(e){}
}
"""
}
