//! Every profile looks like a different device and browser to the sites it visits.
//!
//! Site data (cookies, storage, cache) is already apart per profile. What still ties profiles
//! together is what a page can *measure*: core count, screen size, how this machine renders a
//! canvas, a WebGL frame or an audio buffer. Each profile gets a random seed, made once and kept
//! in its folder, and a script that runs in every page and frame before the page's own scripts. The
//! script gives that profile its own core count, memory, screen and rendering noise, always the same
//! for that profile and different from every other profile.
//!
//! It cannot change the network address (that is what the profile's proxy is for), nor what the
//! engine itself looks like on the wire, nor the fonts the system has.

use crate::network;
#[cfg(test)]
use std::fs;
use std::{io, path::Path};

/// The profile's seed: 16 random bytes made once, kept in `fp_seed`. An error when it cannot be read or
/// kept now: with another one the profile would be another device to the sites it is signed in to.
pub fn seed(dir: &Path) -> io::Result<[u8; 16]> {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let file = dir.join("fp_seed");
    if let Some(s) = network::read_kept(&file)?.and_then(|b| <[u8; 16]>::try_from(b).ok()) {
        return Ok(s);
    }
    // Each RandomState carries fresh random keys: no dependency needed. Not a secret.
    let random = || RandomState::new().build_hasher().finish().to_ne_bytes();
    let mut s = [0u8; 16];
    s[..8].copy_from_slice(&random());
    s[8..].copy_from_slice(&random());
    network::write_atomic(&file, &s, false)?;
    Ok(s)
}

/// Screen sizes that real desktops have.
const SCREENS: [(u32, u32); 8] =
    [(1366, 768), (1440, 900), (1512, 982), (1536, 864), (1680, 1050), (1728, 1117), (1920, 1080), (2560, 1440)];
const CORES: [u32; 6] = [4, 6, 8, 10, 12, 16];
const MEMORY: [u32; 3] = [4, 8, 8];

/// What this seed turns into. Public so a test can compare two profiles.
#[derive(Debug, PartialEq, Eq)]
pub struct Traits {
    pub cores: u32,
    pub memory: u32,
    pub screen: (u32, u32),
}

fn words(seed: &[u8; 16]) -> [u32; 4] {
    std::array::from_fn(|i| u32::from_le_bytes([seed[4 * i], seed[4 * i + 1], seed[4 * i + 2], seed[4 * i + 3]]))
}

pub fn traits(seed: &[u8; 16]) -> Traits {
    let w = words(seed);
    Traits {
        cores: CORES[(w[0] >> 8) as usize % CORES.len()],
        memory: MEMORY[(w[1] >> 8) as usize % MEMORY.len()],
        screen: SCREENS[(w[2] >> 8) as usize % SCREENS.len()],
    }
}

/// The script. `desktop` is false on phones, whose screen is left alone.
pub fn script(seed: &[u8; 16], desktop: bool) -> String {
    let w = words(seed);
    let t = traits(seed);
    // `boot` is also what a worker starts with (`WORKERS`), where these two have other names.
    format!(
        "(function boot(window,Navigator){{const S=[{},{},{},{}],HC={},DM={},DESK={},SW={},SH={};{}{}}})(self,self.Navigator||self.WorkerNavigator);",
        w[0], w[1], w[2], w[3], t.cores, t.memory, desktop, t.screen.0, t.screen.1, BODY, WORKERS
    )
}

/// The phones have a copy of this, and their tests compare it to the letter.
const BODY: &str = r#"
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
"#;

/// Only on the desktop so far: a canvas that is not on the page, and workers, which no engine lets an app
/// put a script into. A worker made of a `blob:` or `data:` address, as fingerprinting scripts do it, gets
/// this whole script in front of its own.
/// ponytail: one loaded from the site (`new Worker('/x.js')`) still sees the real core count (8 at most in
/// WebKit) and draws without noise. Its address, and with it all it loads, would change if it were wrapped too.
const WORKERS: &str = r#"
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
  const d=/^data:([^,]*?)(;base64)?,([^]*)$/i.exec(u);
  if(d)return 'data:'+d[1]+(d[2]?';base64,'+btoa(front+atob(decodeURIComponent(d[3]))):','+encodeURIComponent(front)+d[3]);
}catch(e){}return a};
for(const n of ['Worker','SharedWorker']){
  const W=self[n];if(typeof W!=='function')continue;
  const P=new Proxy(W,{construct:(t,a,as)=>Reflect.construct(t,a.length?[fronted(a[0]),...a.slice(1)]:a,as)});
  fake.set(P,ts.call(W));
  try{Object.defineProperty(self,n,{value:P,writable:true,configurable:true});W.prototype.constructor=P}catch(e){}
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_is_kept_per_profile_and_differs_between_profiles() {
        let root = std::env::temp_dir().join(format!("wisp-fp-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        assert_eq!(seed(&a).unwrap(), seed(&a).unwrap(), "the same profile keeps its seed");
        assert_ne!(seed(&a).unwrap(), seed(&b).unwrap(), "another profile gets another one");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn traits_follow_the_seed() {
        let s = [7u8; 16];
        assert_eq!(traits(&s), traits(&s));
        let distinct = (0u8..64)
            .map(|i| {
                let mut s = [0u8; 16];
                s[0] = i;
                s[5] = i.wrapping_mul(37);
                s[9] = i.wrapping_mul(91);
                let t = traits(&s);
                (t.cores, t.memory, t.screen)
            })
            .collect::<std::collections::HashSet<_>>();
        assert!(distinct.len() > 10, "64 profiles should not look alike: {}", distinct.len());
    }

    #[test]
    fn script_carries_the_seed_and_the_traits() {
        let s = [1u8; 16];
        let js = script(&s, true);
        assert!(js.contains(&format!("HC={}", traits(&s).cores)));
        assert!(js.contains("DESK=true"));
        assert!(script(&s, false).contains("DESK=false"));
        assert_ne!(script(&s, true), script(&[2u8; 16], true));
    }
}
