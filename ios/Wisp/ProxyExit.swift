import CryptoKit
import Foundation
import Network
import UIKit
import WebKit

struct ProxyExit: Decodable, Equatable {
    struct Zone: Decodable, Equatable { let id: String }

    let ip: String
    let country_code: String
    let timezone: Zone
    let latitude: Double?
    let longitude: Double?

    var language: String? {
        guard country_code.utf8.count == 2, country_code.utf8.allSatisfy({ (65...90).contains($0) }),
              let language = Locale.Language(identifier: "und-\(country_code)").maximalIdentifier.split(separator: "-").first,
              language != "und" else { return nil }
        return "\(language)-\(country_code)"
    }

    static func read(_ data: Data) -> Self? {
        guard data.count <= 16_384, let exit = try? JSONDecoder().decode(Self.self, from: data),
              addressOnly(exit.ip) != nil, TimeZone(identifier: exit.timezone.id) != nil else { return nil }
        return exit
    }

    /// Address lookup sends no profile data. A failed proxy or rejected TLS connection ends the request.
    static func lookup(_ proxy: ProxySpec) async -> Self? {
        guard let configuration = proxyConfiguration(proxy) else { return nil }
        let config = URLSessionConfiguration.ephemeral
        config.proxyConfigurations = [configuration]
        config.timeoutIntervalForRequest = 8
        config.timeoutIntervalForResource = 10
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        let session = URLSession(configuration: config, delegate: NoExitRedirect(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let url = URL(string: "https://ipwho.is/?fields=ip,country_code,timezone,latitude,longitude")!
        do {
            let (bytes, response) = try await session.bytes(from: url)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
            var data = Data()
            for try await byte in bytes {
                guard data.count < 16_384 else { return nil }
                data.append(byte)
            }
            return read(data)
        } catch { return nil }
    }

    /// What was last seen of an exit, for the pages that open before the next check.
    struct Seen: Codable {
        let zone: String
        let language: String?
        /// Which proxy setting it was seen through.
        let proxy: String
    }

    /// With no exit known, the page is told UTC and American English, never what the phone says.
    /// `language`: the one chosen for the profile, which comes before the exit's.
    static func script(_ exit: Self?, seen: Seen? = nil, language: String = "") -> WKUserScript {
        var options = URLSettings(exit, seen)
        if !language.isEmpty { options.language = language }
        return script(options)
    }

    /// For a profile that does not follow a proxy: only what was chosen, and the location is left alone. Empty: the phone's.
    static func script(language: String, zone: String) -> WKUserScript {
        script(URLSettings(language: language, zone: zone))
    }

    private static func script(_ options: URLSettings) -> WKUserScript {
        let data = (try? JSONEncoder().encode(options)) ?? Data("{}".utf8)
        let settings = String(decoding: data, as: UTF8.self)
        return WKUserScript(source: "((s)=>{\(body)})(\(settings));", injectionTime: .atDocumentStart, forMainFrameOnly: false)
    }

    private struct URLSettings: Encodable {
        let zone: String
        var language: String
        let lat: Double?
        let lon: Double?
        /// Whether pages' location requests are answered here.
        let geo: Bool

        init(language: String, zone: String) {
            (self.language, self.zone, lat, lon, geo) = (language, zone, nil, nil, false)
        }

        init(_ exit: ProxyExit?, _ seen: Seen?) {
            geo = true
            zone = exit?.timezone.id ?? seen?.zone ?? "UTC"
            language = (exit == nil ? seen?.language : exit?.language) ?? "en-US"
            lat = exit?.latitude.flatMap { (-90...90).contains($0) ? ($0 * 10).rounded() / 10 : nil }
            lon = exit?.longitude.flatMap { (-180...180).contains($0) ? ($0 * 10).rounded() / 10 : nil }
        }
    }

    private static let body = #"""
const define=(obj,key,value)=>{try{Object.defineProperty(obj,key,{value,writable:true,configurable:true})}catch(_){}};
if(s.language){
  for(const [key,value] of [['language',s.language],['languages',Object.freeze([s.language])]]){
    try{Object.defineProperty(Navigator.prototype,key,{get:()=>value,configurable:true})}catch(_){}
  }
}
if(s.zone){
  const Native=Intl.DateTimeFormat;
  define(Intl,'DateTimeFormat',new Proxy(Native,{
    apply(fn,that,args){return Reflect.apply(fn,that,[args[0]??s.language,{timeZone:s.zone,...args[1]}])},
    construct(fn,args,target){return Reflect.construct(fn,[args[0]??s.language,{timeZone:s.zone,...args[1]}],target)}
  }));
  const fmt=new Native('en-US',{timeZone:s.zone,hourCycle:'h23',year:'numeric',month:'numeric',
    day:'numeric',hour:'numeric',minute:'numeric',second:'numeric',weekday:'short'});
  const fields=d=>Object.fromEntries(fmt.formatToParts(d).map(p=>[p.type,p.value]));
  for(const [method,part,delta] of [['getFullYear','year',0],['getMonth','month',1],['getDate','day',0],
    ['getHours','hour',0],['getMinutes','minute',0],['getSeconds','second',0],['getYear','year',1900]]){
    define(Date.prototype,method,function(){return !Number.isFinite(this.getTime())?NaN:Number(fields(this)[part])-delta});
  }
  define(Date.prototype,'getDay',function(){
    return !Number.isFinite(this.getTime())?NaN:['Sun','Mon','Tue','Wed','Thu','Fri','Sat'].indexOf(fields(this).weekday);
  });
  define(Date.prototype,'getTimezoneOffset',function(){
    if(!Number.isFinite(this.getTime()))return NaN;
    const f=fields(this),d=new Date(0);
    d.setUTCFullYear(+f.year,+f.month-1,+f.day);d.setUTCHours(+f.hour,+f.minute,+f.second,0);
    return Math.round((this.getTime()-d.getTime())/60000);
  });
  for(const key of ['toLocaleString','toLocaleDateString','toLocaleTimeString']){
    const orig=Date.prototype[key];
    define(Date.prototype,key,function(locale,opts){return orig.call(this,locale??s.language,{timeZone:s.zone,...opts})});
  }
}
if(s.geo&&window.Geolocation){
  let next=0;const waits=new Map();
  const get=(yes,no)=>setTimeout(()=>{
    if(s.lat==null||s.lon==null){if(typeof no==='function')no({code:2,message:'Proxy location unavailable'});return;}
    if(typeof yes==='function')yes({coords:{latitude:s.lat,longitude:s.lon,accuracy:16000,altitude:null,
      altitudeAccuracy:null,heading:null,speed:null},timestamp:Date.now()});
  },0);
  define(Geolocation.prototype,'getCurrentPosition',get);
  define(Geolocation.prototype,'watchPosition',(yes,no)=>{const id=++next;waits.set(id,get(yes,no));return id});
  define(Geolocation.prototype,'clearWatch',id=>{clearTimeout(waits.get(id));waits.delete(id)});
}
"""#
}

private final class NoExitRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }
}

extension Hub {
    /// The file `exit` in the profile's folder: on this phone only, no backup, share or account record holds it.
    private func exitFile(_ name: String) -> URL { profiles.root.appendingPathComponent("\(name)/exit") }

    private func mark(_ proxy: ProxySpec) -> String {
        SHA256.hash(data: Data("\(proxy.kind.rawValue)\n\(proxy.host)\n\(proxy.port)\n\(proxy.user)".utf8)).map { String(format: "%02x", $0) }.joined()
    }

    /// The last exit seen through the proxy the profile has now.
    func seenExit(_ name: String) -> ProxyExit.Seen? {
        guard let data = try? Data(contentsOf: exitFile(name)), let seen = try? JSONDecoder().decode(ProxyExit.Seen.self, from: data),
              let proxy = proxy(of: name), seen.proxy == mark(proxy), TimeZone(identifier: seen.zone) != nil else { return nil }
        return seen
    }

    private func keep(_ exit: ProxyExit, through proxy: ProxySpec, of name: String) {
        let seen = ProxyExit.Seen(zone: exit.timezone.id, language: exit.language, proxy: mark(proxy))
        try? JSONEncoder().encode(seen).write(to: exitFile(name), options: .atomic)
    }

    func forgetExit(_ name: String) { try? FileManager.default.removeItem(at: exitFile(name)) }

    struct ProxyCheck {
        let spec: ProxySpec
        let reachable: Bool
        let exit: ProxyExit?
        /// Whether the exit was asked for: only Follow proxy needs it, and asking goes through the proxy.
        let asked: Bool
        let checked: ContinuousClock.Instant
    }

    func proxyCheck(_ name: String) -> ProxyCheck? {
        guard let checked = proxyChecks[name], proxy(of: name) == checked.spec else { return nil }
        return checked
    }

    /// Checks awake profiles and discards results for a changed setting, renamed profile or closed account.
    func monitorProxies() async {
        while !Task.isCancelled {
            if UIApplication.shared.applicationState == .active, mayOpen { await checkProxies() }
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
        }
    }

    /// One look at each awake profile's proxy that is due for one.
    func checkProxies() async {
        let clock = ContinuousClock()
        for name in live.keys.sorted() {
            if Task.isCancelled { return }
            guard let id = profiles.existingStoreID(name), let proxy = proxy(of: name), proxy.kind != .none else { continue }
            let previous = proxyCheck(name)
            let follows = identity(of: name).followsProxy
            if let previous, previous.asked || !follows, previous.checked.duration(to: clock.now) < .seconds(180) { continue }
            let reachable = await reaches(proxy)
            let found = reachable && follows ? await findExit(proxy) : nil
            let exit = found ?? previous?.exit
            guard !Task.isCancelled, mayOpen, live[name] != nil,
                  profiles.existingStoreID(name) == id, self.proxy(of: name) == proxy else { continue }
            proxyChecks[name] = ProxyCheck(spec: proxy, reachable: reachable, exit: exit, asked: follows, checked: clock.now)
            if let found { keep(found, through: proxy, of: name) }
            if identity(of: name).followsProxy, previous?.exit != exit {
                let shown = state.active == name
                sleep(name, snapshot: false)
                if shown { open(name) } else { openBehind(name) }
            }
            publish()
        }
    }
}
