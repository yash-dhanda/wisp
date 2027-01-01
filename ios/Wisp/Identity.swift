import UIKit
import WebKit

/// Which browser a profile says it is, besides its device look (`Fingerprint`), and whether its pages get WebRTC. The files
/// `ua` and `rtc` in the profile's folder, as on Android. Kept on this phone only: no backup or share holds them.
struct Identity: Equatable {
    static let browsers = ["default", "chrome", "windows", "linux"]
    var browser = "default"
    /// A proxied profile has no WebRTC whatever this says.
    var rtcOff = false
    var followsProxy = false
    /// What pages read as their language, like `en-US`; empty for the phone's. The file `lang`.
    var lang = ""
    /// A zone like `Europe/Paris` for pages to read, empty for the phone's. The file `tz`, which holds `auto` to follow the proxy.
    var zone = ""

    static func validLang(_ s: String) -> Bool { s.wholeMatch(of: #/[a-z]{2,3}(-[A-Za-z]{2,4})?/#) != nil }
    static func validZone(_ s: String) -> Bool { (s == "UTC" || s.contains("/")) && TimeZone(identifier: s) != nil }

    /// iPhone has no Chrome of its own to read a version from.
    private static let chrome = "140"

    var isDesktop: Bool { browser == "windows" || browser == "linux" }

    static func label(_ browser: String) -> String {
        switch browser {
        case "chrome": return "iPhone Chrome"
        case "windows": return "Windows Chrome"
        case "linux": return "Linux Chrome"
        default: return "Phone default"
        }
    }

    /// The User-Agent header and `navigator.userAgent`, nil for WebKit's own.
    @MainActor var userAgent: String? {
        let desktop = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/\(Self.chrome).0.0.0 Safari/537.36"
        switch browser {
        case "chrome":
            let os = UIDevice.current.systemVersion.split(separator: ".").prefix(2).joined(separator: "_")
            let device = UIDevice.current.userInterfaceIdiom == .pad ? "iPad; CPU OS" : "iPhone; CPU iPhone OS"
            return "Mozilla/5.0 (\(device) \(os) like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/\(Self.chrome).0.0.0 Mobile/15E148 Safari/604.1"
        case "windows": return "Mozilla/5.0 (Windows NT 10.0; Win64; x64) " + desktop
        case "linux": return "Mozilla/5.0 (X11; Linux x86_64) " + desktop
        default: return nil
        }
    }

    private static let gpuWindows = [
        ("Google Inc. (NVIDIA)", "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 SUPER Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        ("Google Inc. (NVIDIA)", "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        ("Google Inc. (Intel)", "ANGLE (Intel, Intel(R) UHD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        ("Google Inc. (Intel)", "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        ("Google Inc. (AMD)", "ANGLE (AMD, AMD Radeon RX 580 Series Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ]
    private static let gpuLinux = [
        ("Google Inc. (Intel)", "ANGLE (Intel, Mesa Intel(R) UHD Graphics 620 (KBL GT2), OpenGL 4.6)"),
        ("Google Inc. (NVIDIA Corporation)", "ANGLE (NVIDIA Corporation, NVIDIA GeForce GTX 1660/PCIe/SSE2, OpenGL 4.5.0)"),
        ("Google Inc. (AMD)", "ANGLE (AMD, AMD Radeon RX 580 Series (polaris10, LLVM 15.0.7, DRM 3.49, 6.1.0), OpenGL 4.6)"),
    ]

    /// What a desktop's pages read besides the User-Agent, ported from Android's `Persona`, or nil for a phone.
    func script(_ seed: [UInt8]) -> String? {
        guard isDesktop else { return nil }
        let windows = browser == "windows"
        let gpus = windows ? Self.gpuWindows : Self.gpuLinux
        let (vendor, renderer) = gpus[Int(Fingerprint.words(seed)[3] >> 8) % gpus.count]
        return "(()=>{const PLATFORM='\(windows ? "Win32" : "Linux x86_64")',VENDOR='\(vendor)',RENDERER='\(renderer)';\(Self.desktopBody)})();"
    }

    private static let desktopBody = #"""

const ts=Function.prototype.toString,fake=new WeakMap();
const mask=(f,orig)=>{try{fake.set(f,typeof orig==='string'?orig:ts.call(orig))}catch(e){}return f};
try{const t=function toString(){return fake.has(this)?fake.get(this):ts.call(this)};fake.set(t,'function toString() { [native code] }');Function.prototype.toString=t}catch(e){}
const getter=(k,v)=>mask({['get '+k]:()=>v}['get '+k],'function get '+k+'() { [native code] }');
const def=(o,k,v)=>{try{Object.defineProperty(o,k,{get:getter(k,v),configurable:true,enumerable:true})}catch(e){}};
const repl=(o,k,f)=>{const orig=o[k];const m={[k](...a){return f.apply(this,a)}}[k];try{Object.defineProperty(m,'length',{value:orig.length})}catch(e){}o[k]=mask(m,orig)};
def(Navigator.prototype,'platform',PLATFORM);
def(Navigator.prototype,'maxTouchPoints',0);
def(Navigator.prototype,'vendor','Google Inc.');
try{delete Navigator.prototype.standalone}catch(e){}
try{Object.defineProperty(window,'devicePixelRatio',{get:getter('devicePixelRatio',1),configurable:true,enumerable:true})}catch(e){}
for(const k of ['TouchEvent','Touch','TouchList','orientation','onorientationchange'])try{delete window[k]}catch(e){}
for(const o of [window,Window.prototype,Document.prototype,HTMLElement.prototype,Element.prototype])for(const k of ['ontouchstart','ontouchend','ontouchmove','ontouchcancel','onorientationchange'])try{delete o[k]}catch(e){}
for(const n of ['WebGLRenderingContext','WebGL2RenderingContext']){
  const P=window[n]&&window[n].prototype;if(!P)continue;
  const o=P.getParameter;
  repl(P,'getParameter',function(p){if(p===37445)return VENDOR;if(p===37446)return RENDERER;return o.apply(this,arguments)});
}
try{
const names=['PDF Viewer','Chrome PDF Viewer','Chromium PDF Viewer','Microsoft Edge PDF Viewer','WebKit built-in PDF'];
const P=window.Plugin?Plugin.prototype:Object.prototype,M=window.MimeType?MimeType.prototype:Object.prototype;
const mimes=['application/pdf','text/pdf'].map(type=>Object.setPrototypeOf(Object.defineProperties({},{type:{value:type},suffixes:{value:'pdf'},description:{value:'Portable Document Format'},enabledPlugin:{get:()=>plugins[0]}}),M));
const plugins=names.map(name=>Object.setPrototypeOf(Object.defineProperties({},{name:{value:name},filename:{value:'internal-pdf-viewer'},description:{value:'Portable Document Format'},length:{value:2},0:{value:mimes[0]},1:{value:mimes[1]}}),P));
const arr=(list,proto,key)=>{const a=Object.create(proto);Object.defineProperty(a,'length',{value:list.length});list.forEach((x,i)=>{Object.defineProperty(a,i,{value:x,enumerable:true});Object.defineProperty(a,x[key],{value:x})});
  Object.defineProperty(a,'item',{value:function item(i){return list[i]||null}});
  Object.defineProperty(a,'namedItem',{value:function namedItem(n){return list.find(x=>x[key]===n)||null}});
  Object.defineProperty(a,Symbol.iterator,{value:function(){return list[Symbol.iterator]()}});return a};
def(Navigator.prototype,'plugins',arr(plugins,window.PluginArray?PluginArray.prototype:Object.prototype,'name'));
def(Navigator.prototype,'mimeTypes',arr(mimes,window.MimeTypeArray?MimeTypeArray.prototype:Object.prototype,'type'));
def(Navigator.prototype,'pdfViewerEnabled',true);
}catch(e){}

"""#
}

extension Hub {
    func identity(of name: String) -> Identity {
        func read(_ file: String) -> String {
            guard validName(name) else { return "" }
            return (try? String(contentsOf: profiles.root.appendingPathComponent("\(name)/\(file)"), encoding: .utf8))?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        }
        let browser = read("ua")
        let lang = read("lang"), tz = read("tz")
        return Identity(browser: Identity.browsers.contains(browser) ? browser : "default", rtcOff: read("rtc") == "off", followsProxy: tz == "auto",
                        lang: Identity.validLang(lang) ? lang : "", zone: Identity.validZone(tz) ? tz : "")
    }

    /// Save it and, if the profile is awake, open its page again as that browser. Returns why not.
    func setIdentity(_ name: String, _ new: Identity) -> String? {
        guard profiles.exists(name) else { return "No profile named \(name)." }
        guard Identity.browsers.contains(new.browser) else { return "wisp does not know that browser." }
        guard new.lang.isEmpty || Identity.validLang(new.lang) else { return "Write the language like en-US." }
        guard new.zone.isEmpty || Identity.validZone(new.zone) else { return "Write the time zone like Europe/Paris." }
        if new == identity(of: name) { return nil }
        do {
            for (file, value) in [("ua", new.browser == "default" ? "" : new.browser), ("rtc", new.rtcOff ? "off" : ""), ("tz", new.followsProxy ? "auto" : new.zone), ("lang", new.lang)] {
                let url = profiles.root.appendingPathComponent("\(name)/\(file)")
                if !value.isEmpty { try value.write(to: url, atomically: true, encoding: .utf8) }
                else if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            }
        } catch {
            return "Could not save: \(error.localizedDescription)"
        }
        guard live[name] != nil else { return nil }
        let shown = state.active == name
        sleep(name, snapshot: false)
        if shown { open(name) } else { openBehind(name) }
        return nil
    }

    /// Before a profile's page is made. Throws when WebRTC is to be off and cannot be.
    func wear(_ identity: Identity, _ config: WKWebViewConfiguration, seed: [UInt8]) throws {
        if identity.isDesktop { config.defaultWebpagePreferences.preferredContentMode = .desktop }
        if let js = identity.script(seed) {
            config.userContentController.addUserScript(WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        }
        if identity.rtcOff && !turnOffDirectUDP(config.preferences, proxied: false) { throw ProxyProblem("this iOS version does not let wisp turn off WebRTC.") }
    }

    // MARK: a newer copy from the account

    /// What a profile has on this phone alone goes into `folder`, the copy that is about to take its place. Returns the
    /// scripts that are off in it, which removing it forgets.
    func keepLocal(of name: String, into folder: URL) -> [String] {
        for file in ["ua", "rtc", "tz", "lang", "exit", "scriptvalues"] {
            try? FileManager.default.copyItem(at: profiles.root.appendingPathComponent("\(name)/\(file)"), to: folder.appendingPathComponent(file))
        }
        return scripting.store.list().filter { $0.off.contains(name) }.map(\.id)
    }
}
