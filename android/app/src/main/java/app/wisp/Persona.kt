package app.wisp

/**
 * What a profile's pages read about the browser, so the parts agree with each other: the timezone of the
 * proxy's exit address, the platform, touch and graphics card of the chosen user-agent, and what WebRTC may
 * say. Runs before a page's own scripts, after [Fingerprint]. shortcut: scripts only. Header values (language,
 * client hints) are set in Engine; local-time setters and `new Date(y, m, d)` still use the phone's zone.
 */
object Persona {
    private val GPU_WINDOWS = listOf(
        "Google Inc. (NVIDIA)" to "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 SUPER Direct3D11 vs_5_0 ps_5_0, D3D11)",
        "Google Inc. (NVIDIA)" to "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
        "Google Inc. (Intel)" to "ANGLE (Intel, Intel(R) UHD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)",
        "Google Inc. (Intel)" to "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)",
        "Google Inc. (AMD)" to "ANGLE (AMD, AMD Radeon RX 580 Series Direct3D11 vs_5_0 ps_5_0, D3D11)",
    )
    private val GPU_LINUX = listOf(
        "Google Inc. (Intel)" to "ANGLE (Intel, Mesa Intel(R) UHD Graphics 620 (KBL GT2), OpenGL 4.6)",
        "Google Inc. (NVIDIA Corporation)" to "ANGLE (NVIDIA Corporation, NVIDIA GeForce GTX 1660/PCIe/SSE2, OpenGL 4.5.0)",
        "Google Inc. (AMD)" to "ANGLE (AMD, AMD Radeon RX 580 Series (polaris10, LLVM 15.0.7, DRM 3.49, 6.1.0), OpenGL 4.6)",
    )

    fun isDesktop(ua: String) = ua == "windows" || ua == "linux"

    /** The script for a profile, or "" when nothing changes. `proxied`: it has a proxy, so WebRTC goes relay only. */
    fun script(look: Look, seed: ByteArray, proxied: Boolean): String {
        val pieces = buildList {
            if (look.lang.isNotEmpty()) add(language(look.lang))
            if (isDesktop(look.ua)) { add(desktop(look.ua, seed)); add(PLUGINS) }
            look.zone?.let { add(timezone(it)) }
            if (look.tz == "auto" && validGeo(look.geo)) add(geolocation(look.geo, seed))
            if (look.rtc == "off") add(RTC_OFF) else if (proxied) add(RTC_RELAY)
        }
        return if (pieces.isEmpty()) "" else "(()=>{$HELPERS${pieces.joinToString("")}})();"
    }

    // Each piece is its own function, so one that cannot apply (a missing API) stops only itself.
    private fun piece(body: String) = "(()=>{try{$body}catch(e){}})();"

    internal val HELPERS = """
const ts=Function.prototype.toString,fake=new WeakMap();
const mask=(f,orig)=>{try{fake.set(f,typeof orig==='string'?orig:ts.call(orig))}catch(e){}return f};
try{const t=function toString(){return fake.has(this)?fake.get(this):ts.call(this)};fake.set(t,'function toString() { [native code] }');Function.prototype.toString=t}catch(e){}
// A native accessor is called "get x", a native method has no .prototype: copy both, or the wrapper shows.
const getter=(k,v)=>mask({['get '+k]:()=>v}['get '+k],'function get '+k+'() { [native code] }');
const def=(o,k,v)=>{try{Object.defineProperty(o,k,{get:getter(k,v),configurable:true,enumerable:true})}catch(e){}};
const repl=(o,k,f)=>{const orig=o[k];const m={[k](...a){return f.apply(this,a)}}[k];try{Object.defineProperty(m,'length',{value:orig.length})}catch(e){}o[k]=mask(m,orig)};
"""

    private fun desktop(ua: String, seed: ByteArray): String {
        val win = ua == "windows"
        val gpus = if (win) GPU_WINDOWS else GPU_LINUX
        val (vendor, renderer) = gpus[((Fingerprint.words(seed)[3] shr 8) % gpus.size).toInt()]
        return piece("""
def(Navigator.prototype,'platform','${if (win) "Win32" else "Linux x86_64"}');
def(Navigator.prototype,'maxTouchPoints',0);
try{Object.defineProperty(window,'devicePixelRatio',{get:getter('devicePixelRatio',1),configurable:true,enumerable:true})}catch(e){}
for(const k of ['TouchEvent','Touch','TouchList'])try{delete window[k]}catch(e){}
for(const o of [window,Window.prototype,Document.prototype,HTMLElement.prototype])for(const k of ['ontouchstart','ontouchend','ontouchmove','ontouchcancel'])try{delete o[k]}catch(e){}
if(window.NetworkInformation)def(NetworkInformation.prototype,'type',undefined);
for(const n of ['WebGLRenderingContext','WebGL2RenderingContext']){
  const P=window[n]&&window[n].prototype;if(!P)continue;
  const o=P.getParameter;
  repl(P,'getParameter',function(p){if(p===37445)return ${js(vendor)};if(p===37446)return ${js(renderer)};return o.apply(this,arguments)});
}
""")
    }

    private fun js(s: String) = "'" + s.replace("\\", "\\\\").replace("'", "\\'") + "'"

    /** `zone` must have passed [validZone]. Makes the date and time APIs read in that zone. */
    internal fun timezone(zone: String): String {
        require(validZone(zone))
        return piece("""
const Z='$zone',RD=Intl.DateTimeFormat;
new RD('en-US',{timeZone:Z});
const fmt=new RD('en-US',{timeZone:Z,hourCycle:'h23',year:'numeric',month:'numeric',day:'numeric',hour:'numeric',minute:'numeric',second:'numeric',weekday:'short'});
const nm=new RD('en-US',{timeZone:Z,timeZoneName:'long'});
const WD={Sun:0,Mon:1,Tue:2,Wed:3,Thu:4,Fri:5,Sat:6},DAY=['Sun','Mon','Tue','Wed','Thu','Fri','Sat'];
const MON=['Jan','Feb','Mar','Apr','May','Jun','Jul','Aug','Sep','Oct','Nov','Dec'];
const parts=t=>{const o={};for(const p of fmt.formatToParts(t))o[p.type]=p.value;return o};
const off=t=>{const p=parts(t);return Math.round((Date.UTC(+p.year,+p.month-1,+p.day,+p.hour%24,+p.minute,+p.second)-Math.floor(t/1000)*1000)/60000)};
const DP=Date.prototype,gt=DP.getTime;
const lg=(k,fn)=>repl(DP,k,function(){const t=gt.call(this);return isNaN(t)?NaN:fn(parts(t))});
lg('getFullYear',p=>+p.year);lg('getMonth',p=>+p.month-1);lg('getDate',p=>+p.day);lg('getDay',p=>WD[p.weekday]);
lg('getHours',p=>+p.hour%24);lg('getMinutes',p=>+p.minute);lg('getSeconds',p=>+p.second);
repl(DP,'getTimezoneOffset',function(){const t=gt.call(this);return isNaN(t)?NaN:0-off(t)});
const pad=(n,w=2)=>String(n).padStart(w,'0');
const gmt=t=>{const m=off(t),a=Math.abs(m);return 'GMT'+(m<0?'-':'+')+pad(Math.floor(a/60))+pad(a%60)};
const zname=t=>{for(const p of nm.formatToParts(t))if(p.type==='timeZoneName')return p.value;return Z};
const dstr=p=>DAY[WD[p.weekday]]+' '+MON[+p.month-1]+' '+pad(p.day)+' '+pad(p.year,4);
const tstr=(p,t)=>pad(+p.hour%24)+':'+pad(p.minute)+':'+pad(p.second)+' '+gmt(t)+' ('+zname(t)+')';
const str=(k,f)=>repl(DP,k,function(){const t=gt.call(this);return isNaN(t)?'Invalid Date':f(parts(t),t)});
str('toString',(p,t)=>dstr(p)+' '+tstr(p,t));str('toDateString',p=>dstr(p));str('toTimeString',(p,t)=>tstr(p,t));
for(const k of ['toLocaleString','toLocaleDateString','toLocaleTimeString']){const o=DP[k];repl(DP,k,function(l,opt){opt=Object.assign({},opt);if(opt.timeZone===undefined)opt.timeZone=Z;return o.call(this,l,opt)})}
const N=function DateTimeFormat(l,o){o=Object.assign({},o);if(o.timeZone===undefined)o.timeZone=Z;return new.target?Reflect.construct(RD,[l,o],new.target):RD(l,o)};
N.prototype=RD.prototype;
try{Object.defineProperty(RD.prototype,'constructor',{value:N,writable:true,configurable:true})}catch(e){}
N.supportedLocalesOf=RD.supportedLocalesOf;
mask(N,RD);Intl.DateTimeFormat=N;
""")
    }

    /** navigator.language(s) say `lang`. The language header the phone sends is not changed (WebView has no per-page setting for it). */
    internal fun language(lang: String): String {
        require(validLang(lang))
        val short = lang.substringBefore('-')
        val list = if (short == lang) "['$lang']" else "['$lang','$short']"
        return piece("const A=Object.freeze($list);def(Navigator.prototype,'language','$lang');def(Navigator.prototype,'languages',A);")
    }

    /** The location pages get when they ask: the proxy's exit, moved a little per profile so two profiles are not at one spot. */
    internal fun geolocation(geo: String, seed: ByteArray): String {
        require(validGeo(geo))
        val (lat, lon) = geo.split(',').map { it.toDouble() }
        val w = Fingerprint.words(seed)
        val dLat = ((w[2] and 0xffff) / 65535.0 - 0.5) * 0.04
        val dLon = ((w[3] and 0xffff) / 65535.0 - 0.5) * 0.04
        val la = "%.5f".format(java.util.Locale.ROOT, (lat + dLat).coerceIn(-90.0, 90.0))
        val lo = "%.5f".format(java.util.Locale.ROOT, (lon + dLon).coerceIn(-180.0, 180.0))
        return piece("""
const LA=$la,LO=$lo;
const pos=()=>{
  const c=Object.setPrototypeOf({latitude:LA,longitude:LO,accuracy:1500+Math.floor(Math.random()*500),altitude:null,altitudeAccuracy:null,heading:null,speed:null},window.GeolocationCoordinates?GeolocationCoordinates.prototype:Object.prototype);
  return Object.setPrototypeOf({coords:c,timestamp:Date.now()},window.GeolocationPosition?GeolocationPosition.prototype:Object.prototype);
};
const G=Geolocation.prototype,timers=new Map();let n=0;
repl(G,'getCurrentPosition',function(ok){if(typeof ok!=='function')throw new TypeError("Failed to execute 'getCurrentPosition' on 'Geolocation': 1 argument required, but only 0 present.");setTimeout(()=>ok(pos()),80+Math.random()*220)});
repl(G,'watchPosition',function(ok){if(typeof ok!=='function')throw new TypeError("Failed to execute 'watchPosition' on 'Geolocation': 1 argument required, but only 0 present.");const id=++n;setTimeout(()=>ok(pos()),80+Math.random()*220);timers.set(id,setInterval(()=>ok(pos()),12000));return id});
repl(G,'clearWatch',function(id){clearInterval(timers.get(id));timers.delete(id)});
if(window.Permissions){const q=Permissions.prototype.query;repl(Permissions.prototype,'query',function(d){if(d&&d.name==='geolocation')return Promise.resolve(Object.setPrototypeOf({state:'granted',onchange:null},window.PermissionStatus?PermissionStatus.prototype:Object.prototype));return q.call(this,d)})}
""")
    }

    /** What desktop Chrome lists: its PDF viewer, five times under different names. A phone has none, which no desktop does. */
    private val PLUGINS = piece("""
const names=['PDF Viewer','Chrome PDF Viewer','Chromium PDF Viewer','Microsoft Edge PDF Viewer','WebKit built-in PDF'];
const mt=[['application/pdf','pdf','Portable Document Format'],['text/pdf','pdf','Portable Document Format']];
const P=window.Plugin?Plugin.prototype:Object.prototype,M=window.MimeType?MimeType.prototype:Object.prototype;
const mimes=mt.map(([type,suffixes,description])=>Object.setPrototypeOf({type,suffixes,description,enabledPlugin:null},M));
const plugins=names.map(name=>{const p=Object.setPrototypeOf({name,filename:'internal-pdf-viewer',description:'Portable Document Format',length:2,0:mimes[0],1:mimes[1]},P);return p});
mimes.forEach(m=>{m.enabledPlugin=plugins[0]});
const arr=(list,proto,key)=>{const a=Object.setPrototypeOf({length:list.length},proto);list.forEach((x,i)=>{a[i]=x;a[x[key]]=x});return a};
const PA=window.PluginArray?PluginArray.prototype:Object.prototype,MA=window.MimeTypeArray?MimeTypeArray.prototype:Object.prototype;
const pa=arr(plugins,PA,'name'),ma=arr(mimes,MA,'type');
for(const [a,list] of [[pa,plugins],[ma,mimes]]){
  Object.defineProperty(a,'item',{value:function item(i){return list[i]||null}});
  Object.defineProperty(a,'namedItem',{value:function namedItem(n){return list.find(x=>(x.name||x.type)===n)||null}});
  Object.defineProperty(a,Symbol.iterator,{value:function(){return list[Symbol.iterator]()}});
}
def(Navigator.prototype,'plugins',pa);def(Navigator.prototype,'mimeTypes',ma);def(Navigator.prototype,'pdfViewerEnabled',true);
""")

    /** WebRTC may only use relay candidates, so a page never learns the phone's own or its real public address. */
    private val RTC_RELAY = piece("""
for(const n of ['RTCPeerConnection','webkitRTCPeerConnection']){
  const O=window[n];if(typeof O!=='function')continue;
  const W=function RTCPeerConnection(cfg){const c=Object.assign({},cfg);c.iceTransportPolicy='relay';const a=[c];for(let i=1;i<arguments.length;i++)a.push(arguments[i]);return Reflect.construct(O,a,new.target||W)};
  W.prototype=O.prototype;
  if(O.generateCertificate)W.generateCertificate=O.generateCertificate;
  try{Object.defineProperty(O.prototype,'constructor',{value:W,writable:true,configurable:true})}catch(e){}
  mask(W,O);window[n]=W;
}
""")

    private val RTC_OFF = piece("""
for(const n of ['RTCPeerConnection','webkitRTCPeerConnection','RTCSessionDescription','RTCIceCandidate','RTCDataChannel','RTCDtlsTransport','RTCIceTransport'])try{delete window[n]}catch(e){}
""")
}
