import Foundation

/// Userscripts, Violentmonkey style: the `==UserScript==` block, which pages a script belongs on, and the JavaScript a page
/// runs. The same rules as Android's `Userscript.kt`.
struct ScriptMeta: Equatable {
    var name = "Unnamed script"
    var namespace = ""
    var version = ""
    var description = ""
    var matches: [String] = []
    var includes: [String] = []
    var excludes: [String] = []
    var excludeMatches: [String] = []
    /// `document-start`, `document-body`, `document-end` (the default) or `document-idle`.
    var runAt = "document-end"
    /// As written: `GM_getValue`, `GM.setValue`, `unsafeWindow`. `none` is dropped (no grants and `none` are the same).
    var grants: [String] = []
    var noFrames = false
    var requires: [String] = []
    var downloadUrl = ""
    var updateUrl = ""
    /// The block as written, for GM_info.scriptMetaStr.
    var block = ""
    /// `@resource name address`: files the script reads by name.
    var resources: [Resource] = []

    struct Resource: Equatable {
        let name: String
        let url: String
    }

    /// Where the script runs: any @match or @include. A script with neither runs nowhere.
    var include: [Rx] { matches.compactMap(ScriptMatch.pattern) + includes.compactMap(ScriptMatch.include) }
    var exclude: [Rx] { excludes.compactMap(ScriptMatch.include) + excludeMatches.compactMap(ScriptMatch.pattern) }

    /// Only http and https pages ever: never file:, data:, about: or wisp's own pages. The page decides the same way.
    func applies(to url: String, isTop: Bool = true) -> Bool {
        if noFrames && !isTop { return false }
        let u = ScriptMatch.normalize(url)
        guard u.hasPrefix("http://") || u.hasPrefix("https://") else { return false }
        return !exclude.contains { $0.test(u) } && include.contains { $0.test(u) }
    }
}

/// A pattern as a regular expression that means the same here and in the page.
struct Rx: Equatable {
    let source: String
    let flags: String

    func test(_ url: String) -> Bool {
        var options: NSRegularExpression.Options = []
        if flags.contains("i") { options.insert(.caseInsensitive) }
        if flags.contains("m") { options.insert(.anchorsMatchLines) }
        if flags.contains("s") { options.insert(.dotMatchesLineSeparators) }
        guard let re = try? NSRegularExpression(pattern: source, options: options) else { return false }
        return re.firstMatch(in: url, range: NSRange(url.startIndex..., in: url)) != nil
    }
}

enum ScriptMatch {
    private static func escape(_ s: some StringProtocol) -> String {
        s.reduce(into: "") { out, c in
            if "\\^$.|?*+()[]{}".contains(c) { out.append("\\") }
            out.append(c)
        }
    }

    private static func glob(_ s: String) -> String { s.split(separator: "*", omittingEmptySubsequences: false).map(escape).joined(separator: ".*") }

    /// The address as the matchers see it: no #fragment, and a path of at least "/".
    static func normalize(_ url: String) -> String {
        let u = String(url.prefix { $0 != "#" })
        guard let scheme = u.range(of: "://") else { return u }
        guard let j = u[scheme.upperBound...].firstIndex(where: { $0 == "/" || $0 == "?" }) else { return u + "/" }
        return u[j] == "?" ? u[..<j] + "/" + u[j...] : u
    }

    /// A Chrome match pattern (scheme, host and path with wildcards, or `<all_urls>`), or nil when it is not valid.
    static func pattern(_ p: String) -> Rx? {
        if p == "<all_urls>" { return Rx(source: "^https?://.*$", flags: "") }
        guard let m = p.wholeMatch(of: #/(\*|https?|file|ftp):\/\/([^\/]*)(\/.*)/#) else { return nil }
        let scheme = String(m.1), path = String(m.3)
        var host = m.2.lowercased()
        var port: String?
        let colon = host.hasPrefix("[") ? host.range(of: "]:").map { host.index(after: $0.lowerBound) } : host.lastIndex(of: ":")
        if let colon {
            port = String(host[host.index(after: colon)...])
            host = String(host[..<colon])
        }
        if let port, port != "*", port.isEmpty || !port.allSatisfy({ ("0"..."9").contains($0) }) { return nil }
        if host.isEmpty && scheme != "file" { return nil }
        let hostRx: String
        if host == "*" {
            hostRx = "[^/]*"
        } else if host.hasPrefix("*.") {
            let rest = host.dropFirst(2)
            if rest.isEmpty || rest.contains("*") { return nil }
            hostRx = "(?:[^/]+\\.)?" + escape(rest)
        } else {
            if host.contains("*") { return nil }
            hostRx = escape(host)
        }
        let portRx: String
        switch port {
        case nil: portRx = host == "*" || host.isEmpty ? "" : "(?::\\d+)?"
        case "*": portRx = ":\\d+"
        case let n?: portRx = ":\(n)"
        }
        return Rx(source: "^\(scheme == "*" ? "https?" : scheme)://\(hostRx)\(portRx)\(glob(path))$", flags: "")
    }

    /// An @include or @exclude: a glob (`*` is anything, case does not matter) or a `/regex/flags`.
    static func include(_ p: String) -> Rx? {
        if let m = p.wholeMatch(of: #/\/(.+)\/([a-z]*)/#) {
            return Rx(source: String(m.1), flags: String("ims".filter { m.2.contains($0) }))
        }
        if p.trimmingCharacters(in: .whitespaces).isEmpty { return nil }
        return Rx(source: "^" + glob(p) + "$", flags: "i")
    }
}

/// The ==UserScript== block of `text`, or nil when there is none.
func parseMetadata(_ text: String) -> ScriptMeta? {
    var lines = text.drop { $0 == "\u{feff}" }.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)[...]
    func marker(_ line: Substring, _ word: String) -> Bool {
        let t = line.trimmingCharacters(in: .whitespaces)
        return t.hasPrefix("//") && t.dropFirst(2).trimmingCharacters(in: .whitespaces) == word
    }
    guard let start = lines.firstIndex(where: { marker($0, "==UserScript==") }) else { return nil }
    lines = lines[(start + 1)...]
    guard let end = lines.firstIndex(where: { marker($0, "==/UserScript==") }) else { return nil }
    let block = lines[..<end]
    var values: [String: [String]] = [:]
    for line in block {
        let t = line.trimmingCharacters(in: .whitespaces)
        guard t.hasPrefix("//"), let m = t.dropFirst(2).trimmingCharacters(in: .whitespaces).wholeMatch(of: #/@([A-Za-z][A-Za-z0-9_-]*)(?:[ \t]+(.*))?/#) else { continue }
        values[m.1.lowercased(), default: []].append(m.2.map { $0.trimmingCharacters(in: .whitespaces) } ?? "")
    }
    func one(_ key: String) -> String { values[key]?.first ?? "" }
    func all(_ key: String) -> [String] { (values[key] ?? []).filter { !$0.isEmpty } }
    var m = ScriptMeta()
    if !one("name").isEmpty { m.name = one("name") }
    m.namespace = one("namespace")
    m.version = one("version")
    m.description = one("description")
    m.matches = all("match")
    m.includes = all("include")
    m.excludes = all("exclude")
    m.excludeMatches = all("exclude-match")
    let at = one("run-at").lowercased()
    if ["document-start", "document-body", "document-end", "document-idle"].contains(at) { m.runAt = at }
    m.grants = all("grant").filter { $0 != "none" }
    m.noFrames = values["noframes"] != nil
    m.requires = all("require")
    m.resources = all("resource").compactMap { line in
        let p = line.split(maxSplits: 1, whereSeparator: \.isWhitespace)
        return p.count == 2 ? ScriptMeta.Resource(name: String(p[0]), url: p[1].trimmingCharacters(in: .whitespaces)) : nil
    }
    m.downloadUrl = one("downloadurl")
    m.updateUrl = one("updateurl")
    m.block = (["// ==UserScript=="] + block.map(String.init) + ["// ==/UserScript=="]).joined(separator: "\n")
    return m
}

/// An address that is a userscript to install: http or https, and the path ends in .user.js.
func isUserscriptURL(_ url: String) -> Bool {
    guard url.hasPrefix("http://") || url.hasPrefix("https://") else { return false }
    return url.prefix { $0 != "#" && $0 != "?" }.lowercased().hasSuffix(".user.js")
}

/// Writes the JavaScript the page runs: one source per script, so a script that does not parse never takes another down.
/// It runs in the page's own world (`unsafeWindow` is `window`) and has no way out of its own: every request it makes is the
/// page's, so it takes the profile's proxy and is held to the page's rules (CORS, CSP).
enum UserscriptJS {
    /// The first line of each source, so that a page's userscripts can be told from wisp's other scripts.
    static let mark = "//wisp-userscript\n"

    static func string(_ s: String) -> String {
        var out = "\""
        for c in s.unicodeScalars {
            switch c {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            case "<", "\u{2028}", "\u{2029}": out += String(format: "\\u%04x", c.value)
            default: if c.value < 0x20 { out += String(format: "\\u%04x", c.value) } else { out.unicodeScalars.append(c) }
            }
        }
        return out + "\""
    }

    private static func list(_ l: [String]) -> String { "[" + l.map(string).joined(separator: ",") + "]" }
    private static func rules(_ l: [Rx]) -> String { "[" + l.map { "rx(\(string($0.source)),\(string($0.flags)))" }.joined(separator: ",") + "]" }

    /// What a script can be given; `GM_x` and `GM.x` forms are both ways of asking for the same thing.
    private static let params = ["unsafeWindow", "GM", "GM_info", "GM_addStyle", "GM_getValue", "GM_setValue", "GM_deleteValue",
                                 "GM_listValues", "GM_openInTab", "GM_xmlhttpRequest", "GM_log", "GM_registerMenuCommand",
                                 "GM_unregisterMenuCommand", "GM_setClipboard", "GM_getResourceText", "GM_getResourceURL"]

    /// The @resource files as the JavaScript list a page gets: name, type, base64.
    static func resources(_ files: [(name: String, type: String, data: Data)]) -> String {
        files.isEmpty ? "" : "[" + files.map { list([$0.name, $0.type, $0.data.base64EncodedString()]) }.joined(separator: ",") + "]"
    }

    /// The JavaScript for one script, with what it has saved in this profile. It checks the page's address itself, so the
    /// same text is installed for every page.
    static func script(_ s: UserScript, token: String, bridge: String, values: [String: String], menuKey: String = "") -> String {
        let m = s.meta
        let info = "{script:{name:\(string(m.name)),namespace:\(string(m.namespace)),version:\(string(m.version))"
            + ",description:\(string(m.description)),matches:\(list(m.matches)),includes:\(list(m.includes))"
            + ",excludes:\(list(m.excludes)),excludeMatches:\(list(m.excludeMatches)),grant:\(list(m.grants))"
            + ",runAt:\(string(m.runAt)),noframes:\(m.noFrames),uuid:\(string(s.id))}"
            + ",scriptMetaStr:\(string(m.block)),scriptHandler:\"wisp\",version:\"1\",injectInto:\"page\"}"
        let start: String
        switch m.runAt {
        case "document-start": start = "go();"
        case "document-body":
            start = "if(document.body)go();else{var mo=new MutationObserver(function(){if(document.body){mo.disconnect();go();}});mo.observe(document,{childList:true,subtree:true});}"
        case "document-idle": start = "ready(function(){setTimeout(go,0);});"
        default: start = "ready(go);"
        }
        let saved = (try? JSONSerialization.data(withJSONObject: values)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        let grants = "{" + m.grants.map { "\(string($0)):true" }.joined(separator: ",") + "}"
        return mark + "(function(){\n"
            + "var NAME=\(string(bridge)),TOK=\(string(token)),MKEY=\(string(menuKey)),MAX=\(valuesMaxChars);\n" + prelude + "\n"
            + (m.noFrames ? "if(!topWin)return;\n" : "")
            + "var inc=\(rules(m.include)),exc=\(rules(m.exclude));\n"
            + "if(any(exc)||!any(inc))return;\n"
            + "var api=mk(\(info),\(grants),\(string(saved)),\(s.resources.isEmpty ? "[]" : s.resources));\n"
            + "var names=\(list(params));\n"
            + "function run(\(params.joined(separator: ","))){\n" + s.required + (s.required.isEmpty ? "" : "\n;\n") + s.source + "\n}\n"
            + "function go(){try{run.apply(window,names.map(function(n){return api[n];}));}catch(e){console.error('wisp userscript '+\(string(m.name))+':',e);}}\n"
            + start + "\n})();\n"
    }

    private static let prelude = #"""
var P=location.protocol;if(P!=='http:'&&P!=='https:')return;
var topWin;try{topWin=window.top===window;}catch(e){topWin=false;}
var url=location.href.split('#')[0];
// Taken before any script of the page can stand in the way: the token goes nowhere else.
var SEND=null;try{var H=window.webkit.messageHandlers[NAME];SEND=H.postMessage.bind(H);}catch(e){}
var F=typeof window.fetch==='function'?window.fetch.bind(window):null;
function rx(s,f){try{return new RegExp(s,f);}catch(e){return null;}}
function any(l){for(var i=0;i<l.length;i++){if(l[i]&&l[i].test(url))return true;}return false;}
function ready(fn){if(document.readyState!=='loading')fn();else{var h=function(){document.removeEventListener('DOMContentLoaded',h);fn();};document.addEventListener('DOMContentLoaded',h);}}
function send(op,k,v){if(SEND){try{SEND({t:TOK,op:op,k:k,v:v});}catch(e){}}}
function mk(info,g,saved,res){
  function file(n){for(var i=0;i<res.length;i++){if(res[i][0]===String(n))return res[i];}throw new Error('there is no @resource '+n);}
  function resText(n){var b=atob(file(n)[2]),a=new Uint8Array(b.length);for(var i=0;i<b.length;i++)a[i]=b.charCodeAt(i);return new TextDecoder().decode(a);}
  function resUrl(n){var f=file(n);return 'data:'+f[1]+';base64,'+f[2];}
  // The commands of every script of the page, for wisp's menu. Only who has the key, wisp and the scripts, can use them.
  var menu=null,MENU=NAME+'m';
  if(topWin&&MKEY&&(g.GM_registerMenuCommand||g.GM_unregisterMenuCommand||g['GM.registerMenuCommand'])){
    if(!window[MENU]){(function(){var all={},n=0,key=MKEY;Object.defineProperty(window,MENU,{value:function(k,what,a,b,c,d,e){
      if(k!==key)return;var i,m;
      if(what==='list'){var out=[];for(i in all){m=all[i];out.push([+i,m.script,m.text]);}return JSON.stringify(out);}
      if(what==='run'){m=all[a];if(m){try{m.run();}catch(err){console.error(err);}}return;}
      var at=0;for(i in all){if(all[i].uuid===a&&all[i].id===b)at=+i;}
      if(what==='del'){if(at)delete all[at];return;}
      all[at||++n]={uuid:a,id:b,script:e,text:String(c).slice(0,100),run:d};
    }});})();}
    menu=window[MENU];
  }
  var own=0;
  function register(text,fn,o){var id=o&&typeof o==='object'&&o.id!=null?o.id:++own;if(menu){menu(MKEY,'add',info.script.uuid,id,text,fn,info.script.name);send('menu','');}return id;}
  function unregister(id){if(menu){menu(MKEY,'del',info.script.uuid,id);send('menu','');}}
  var mem=new Map();try{var o0=JSON.parse(saved);Object.keys(o0).forEach(function(k){mem.set(k,o0[k]);});}catch(e){}
  function getV(k,d){var r=mem.get(String(k));if(r===undefined)return d;try{return JSON.parse(r);}catch(e){return d;}}
  function setV(k,v){var j;try{j=JSON.stringify(v);}catch(e){return;}
    if(j===undefined){delV(k);return;}
    k=String(k);var used=k.length+j.length;mem.forEach(function(x,y){if(y!==k)used+=x.length+y.length;});
    if(used>MAX){console.warn('wisp: userscript value not saved (over 1 MB)');return;}
    mem.set(k,j);send('set',k,j);}
  function delV(k){mem.delete(String(k));send('del',String(k));}
  function listV(){return Array.from(mem.keys());}
  function addStyle(css){var s=document.createElement('style');s.textContent=String(css);
    var h=document.head||document.documentElement;
    if(h)h.appendChild(s);else{var mo=new MutationObserver(function(){var h2=document.head||document.documentElement;if(h2){mo.disconnect();h2.appendChild(s);}});mo.observe(document,{childList:true});}
    return s;}
  function openTab(u){var abs=String(new URL(String(u),location.href));send('open',abs);return {close:function(){},closed:false,onclose:null};}
  function log(){try{console.log.apply(console,arguments);}catch(e){}}
  function noop(){}
  function clip(t){try{if(navigator.clipboard)navigator.clipboard.writeText(String(t));}catch(e){}}
  function xhr(d){
    d=d||{};var ctl=typeof AbortController==='function'?new AbortController():null,done=false,timer=null;
    var h=new Headers();try{for(var k in (d.headers||{}))h.append(k,d.headers[k]);}catch(e){}
    var method=String(d.method||'GET').toUpperCase();
    var init={method:method,headers:h,credentials:d.anonymous?'omit':'include',redirect:d.redirect||'follow'};
    if(ctl)init.signal=ctl.signal;
    if(d.data!=null&&method!=='GET'&&method!=='HEAD')init.body=d.data;
    function call(n,a){try{if(typeof d[n]==='function')d[n](a);}catch(e){console.error(e);}}
    function fail(n,err){if(done)return;done=true;clearTimeout(timer);var o={readyState:4,status:0,statusText:'',responseText:'',response:null,responseHeaders:'',finalUrl:d.url,error:String(err),context:d.context};call('onreadystatechange',o);call(n,o);call('onloadend',o);}
    if(!F){fail('onerror','fetch is not available');return {abort:noop};}
    if(d.timeout>0)timer=setTimeout(function(){if(!done){fail('ontimeout','timeout');if(ctl)ctl.abort();}},d.timeout);
    var rt=d.responseType||'';
    F(String(new URL(String(d.url),location.href)),init).then(function(r){
      var hs='';try{r.headers.forEach(function(v,k){hs+=k+': '+v+'\r\n';});}catch(e){}
      var p=rt==='arraybuffer'?r.arrayBuffer():rt==='blob'?r.blob():r.text();
      return p.then(function(body){
        if(done)return;done=true;clearTimeout(timer);
        var text=typeof body==='string'?body:'',resp=body;
        if(rt==='json'){try{resp=JSON.parse(text);}catch(e){resp=null;}}
        var o={readyState:4,status:r.status,statusText:r.statusText,responseText:text,response:resp,responseHeaders:hs,finalUrl:r.url,context:d.context};
        call('onreadystatechange',o);call('onload',o);call('onloadend',o);
      });
    }).catch(function(e){if(done)return;if(e&&e.name==='AbortError')fail('onabort',e);else fail('onerror',e);});
    return {abort:function(){fail('onabort','abort');if(ctl)ctl.abort();}};
  }
  var api={unsafeWindow:window};
  if(g.GM_info)api.GM_info=info;
  if(g.GM_addStyle)api.GM_addStyle=addStyle;
  if(g.GM_getValue)api.GM_getValue=getV;
  if(g.GM_setValue)api.GM_setValue=setV;
  if(g.GM_deleteValue)api.GM_deleteValue=delV;
  if(g.GM_listValues)api.GM_listValues=listV;
  if(g.GM_openInTab)api.GM_openInTab=openTab;
  if(g.GM_xmlhttpRequest)api.GM_xmlhttpRequest=xhr;
  if(g.GM_log)api.GM_log=log;
  if(g.GM_registerMenuCommand)api.GM_registerMenuCommand=register;
  if(g.GM_unregisterMenuCommand)api.GM_unregisterMenuCommand=unregister;
  if(g.GM_getResourceText)api.GM_getResourceText=resText;
  if(g.GM_getResourceURL)api.GM_getResourceURL=resUrl;
  if(g.GM_setClipboard)api.GM_setClipboard=clip;
  var gm={},any_=false;
  function put(n,v){if(g['GM.'+n]){gm[n]=v;any_=true;}}
  put('info',info);
  put('getValue',function(k,d){return Promise.resolve(getV(k,d));});
  put('setValue',function(k,v){setV(k,v);return Promise.resolve();});
  put('deleteValue',function(k){delV(k);return Promise.resolve();});
  put('listValues',function(){return Promise.resolve(listV());});
  put('addStyle',function(c){return Promise.resolve(addStyle(c));});
  put('openInTab',function(u){return Promise.resolve(openTab(u));});
  put('log',log);
  put('registerMenuCommand',register);
  put('getResourceText',function(n){return new Promise(function(ok){ok(resText(n));});});
  put('getResourceUrl',function(n){return new Promise(function(ok){ok(resUrl(n));});});
  put('setClipboard',function(t){clip(t);return Promise.resolve();});
  put('xmlHttpRequest',function(d){return new Promise(function(res,rej){var o={};for(var k in d)o[k]=d[k];o.onload=res;o.onerror=rej;o.ontimeout=rej;o.onabort=rej;xhr(o);});});
  if(any_)api.GM=gm;
  return api;
}
"""#
}
