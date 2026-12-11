import Foundation
import WebKit

/// Every profile looks like a different device and browser to the sites it visits. Port of
/// `src/fingerprint.rs`: the same tables, the same derivation from the seed and the same script body,
/// so a seed gives identical values on every platform. `desktop` is false on iPhone: the screen is
/// left alone (an iPhone must not pretend to be a desktop).
enum Fingerprint {
    /// Screen sizes that real desktops have.
    static let screens: [(Int, Int)] =
        [(1366, 768), (1440, 900), (1512, 982), (1536, 864), (1680, 1050), (1728, 1117), (1920, 1080), (2560, 1440)]
    static let cores: [UInt32] = [4, 6, 8, 10, 12, 16]
    static let memory: [UInt32] = [4, 8, 8]

    struct Traits: Equatable {
        var cores: UInt32
        var memory: UInt32
        var screen: (Int, Int)
        static func == (a: Traits, b: Traits) -> Bool { a.cores == b.cores && a.memory == b.memory && a.screen == b.screen }
    }

    /// Four little-endian u32 words of the 16 seed bytes.
    static func words(_ seed: [UInt8]) -> [UInt32] {
        precondition(seed.count == 16, "a seed is 16 bytes")
        return (0..<4).map { (i: Int) -> UInt32 in
            var w: UInt32 = 0
            for b in 0..<4 { w |= UInt32(seed[4 * i + b]) << UInt32(8 * b) }
            return w
        }
    }

    static func traits(_ seed: [UInt8]) -> Traits {
        let w = words(seed)
        return Traits(cores: cores[Int(w[0] >> 8) % cores.count],
                      memory: memory[Int(w[1] >> 8) % memory.count],
                      screen: screens[Int(w[2] >> 8) % screens.count])
    }

    /// The script text, as the Rust `script` builds it.
    static func script(_ seed: [UInt8], desktop: Bool) -> String {
        let w = words(seed)
        let t = traits(seed)
        return "(()=>{const S=[\(w[0]),\(w[1]),\(w[2]),\(w[3])],HC=\(t.cores),DM=\(t.memory),DESK=\(desktop),SW=\(t.screen.0),SH=\(t.screen.1);\(body)})();"
    }

    /// Runs at document start in every frame, before the page's own scripts.
    static func userScript(_ seed: [UInt8], desktop: Bool) -> WKUserScript {
        WKUserScript(source: script(seed, desktop: desktop), injectionTime: .atDocumentStart, forMainFrameOnly: false)
    }

    /// Identical to `BODY` in src/fingerprint.rs; keep the two in step.
    static let body = #"""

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

"""#
}
