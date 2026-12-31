package app.wisp

/** One userscript's ==UserScript== block, read the way Violentmonkey reads it. */
data class ScriptMeta(
    val name: String,
    val namespace: String = "",
    val version: String = "",
    val description: String = "",
    val matches: List<String> = emptyList(),
    val includes: List<String> = emptyList(),
    val excludes: List<String> = emptyList(),
    val excludeMatches: List<String> = emptyList(),
    /** `document-start`, `document-body`, `document-end` (the default) or `document-idle`. */
    val runAt: String = "document-end",
    /** As written: `GM_getValue`, `GM.setValue`, `unsafeWindow`. `none` is dropped (no grants and `none` are the same). */
    val grants: List<String> = emptyList(),
    val noFrames: Boolean = false,
    val requires: List<String> = emptyList(),
    val downloadUrl: String = "",
    val updateUrl: String = "",
    /** The block as written, for GM_info.scriptMetaStr. */
    val block: String = "",
    /** `@resource name address`: files the script reads by name. */
    val resources: List<Pair<String, String>> = emptyList(),
) {
    /** Where the script runs: any @match or @include, and no @exclude or @exclude-match. A script with neither runs nowhere. */
    private val inc: List<Rx> by lazy { matches.mapNotNull { Match.pattern(it) } + includes.mapNotNull { Match.include(it) } }
    private val exc: List<Rx> by lazy { excludes.mapNotNull { Match.include(it) } + excludeMatches.mapNotNull { Match.pattern(it) } }

    fun includeRx(): List<Rx> = inc
    fun excludeRx(): List<Rx> = exc

    /** Only http and https pages ever: never file:, content:, about: or wisp's own pages. */
    fun appliesTo(rawUrl: String, isTop: Boolean = true): Boolean {
        if (noFrames && !isTop) return false
        val u = Match.normalize(rawUrl)
        if (!u.startsWith("http://") && !u.startsWith("https://")) return false
        if (exc.any { it.test(u) }) return false
        return inc.any { it.test(u) }
    }
}

/** A pattern as a regular expression that means the same in Kotlin (java.util.regex) and in the page (JavaScript). */
class Rx(val source: String, val flags: String) {
    private val re: Regex? by lazy {
        val opts = buildSet {
            if ('i' in flags) add(RegexOption.IGNORE_CASE)
            if ('m' in flags) add(RegexOption.MULTILINE)
            if ('s' in flags) add(RegexOption.DOT_MATCHES_ALL)
        }
        runCatching { Regex(source, opts) }.getOrNull()
    }
    fun test(url: String): Boolean = re?.containsMatchIn(url) == true
}

object Match {
    private fun esc(s: String) = buildString { for (c in s) { if (c in "\\^\$.|?*+()[]{}") append('\\'); append(c) } }

    /** The address as the matchers see it: no #fragment, and a path of at least "/". */
    fun normalize(url: String): String {
        val u = url.substringBefore('#')
        val i = u.indexOf("://")
        if (i < 0) return u
        val j = u.indexOfAny(charArrayOf('/', '?'), i + 3)
        return when {
            j < 0 -> "$u/"
            u[j] == '?' -> u.substring(0, j) + "/" + u.substring(j)
            else -> u
        }
    }

    /** A Chrome match pattern (scheme, host and path with wildcards, or `<all_urls>`), or null when it is not valid. */
    fun pattern(p: String): Rx? {
        if (p == "<all_urls>") return Rx("^https?://.*$", "")
        val m = Regex("^(\\*|https?|file|ftp)://([^/]*)(/.*)$").find(p) ?: return null
        val scheme = m.groupValues[1]
        var host = m.groupValues[2].lowercase()
        val path = m.groupValues[3]
        var port: String? = null
        val colon = if (host.startsWith("[")) host.indexOf("]:").let { if (it < 0) -1 else it + 1 } else host.lastIndexOf(':')
        if (colon >= 0) { port = host.substring(colon + 1); host = host.substring(0, colon) }
        if (port != null && port != "*" && (port.isEmpty() || !port.all { it in '0'..'9' })) return null
        if (host.isEmpty() && scheme != "file") return null
        val hostRx = when {
            host == "*" -> "[^/]*"
            host.startsWith("*.") -> if ('*' in host.drop(2) || host.length == 2) return null else "(?:[^/]+\\.)?" + esc(host.drop(2))
            '*' in host -> return null
            else -> esc(host)
        }
        val portRx = when {
            port == null -> if (host == "*" || host.isEmpty()) "" else "(?::\\d+)?"
            port == "*" -> ":\\d+"
            else -> ":$port"
        }
        val schemeRx = if (scheme == "*") "https?" else scheme
        val pathRx = path.split('*').joinToString(".*") { esc(it) }
        return Rx("^$schemeRx://$hostRx$portRx$pathRx$", "")
    }

    /** An @include or @exclude: a glob (`*` is anything, case does not matter) or a `/regex/flags`. */
    fun include(p: String): Rx? {
        val m = Regex("^/(.+)/([a-z]*)$").find(p)
        if (m != null) return Rx(m.groupValues[1], m.groupValues[2].filter { it in "ims" }.toSet().joinToString(""))
        if (p.isBlank()) return null
        return Rx("^" + p.split('*').joinToString(".*") { esc(it) } + "$", "i")
    }
}

private val BLOCK = Regex("(?s)//[ \\t]*==UserScript==[ \\t]*\\r?\\n(.*?)\\r?\\n[ \\t]*//[ \\t]*==/UserScript==")
private val LINE = Regex("^[ \\t]*//[ \\t]*@([A-Za-z][A-Za-z0-9_-]*)(?:[ \\t]+(.*?))?[ \\t]*$")

/** Read the ==UserScript== block of `text`, or null when there is none. */
fun parseMetadata(text: String): ScriptMeta? {
    val m = BLOCK.find(text.removePrefix("\uFEFF")) ?: return null
    val values = LinkedHashMap<String, MutableList<String>>()
    for (raw in m.groupValues[1].lines()) {
        val l = LINE.find(raw.trimEnd('\r')) ?: continue
        values.getOrPut(l.groupValues[1].lowercase()) { mutableListOf() }.add(l.groupValues[2])
    }
    fun one(k: String) = values[k]?.firstOrNull().orEmpty().trim()
    fun all(k: String) = values[k].orEmpty().map { it.trim() }.filter { it.isNotEmpty() }
    val runAt = one("run-at").lowercase().takeIf { it in setOf("document-start", "document-body", "document-end", "document-idle") } ?: "document-end"
    return ScriptMeta(
        name = one("name").ifEmpty { "Unnamed script" },
        namespace = one("namespace"), version = one("version"), description = one("description"),
        matches = all("match"), includes = all("include"), excludes = all("exclude"), excludeMatches = all("exclude-match"),
        runAt = runAt,
        grants = all("grant").filter { it != "none" },
        noFrames = values.containsKey("noframes"),
        requires = all("require"),
        downloadUrl = one("downloadurl"), updateUrl = one("updateurl"),
        block = "// ==UserScript==\n" + m.groupValues[1].lines().joinToString("\n") { it.trimEnd('\r') } + "\n// ==/UserScript==",
        resources = all("resource").mapNotNull { r -> r.split(Regex("\\s+"), 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } },
    )
}

/** An address that is a userscript to install: http or https, and the path ends in .user.js. */
fun isUserscriptUrl(url: String): Boolean {
    if (!url.startsWith("http://") && !url.startsWith("https://")) return false
    return url.substringBefore('#').substringBefore('?').lowercase().endsWith(".user.js")
}

const val SCRIPT_MAX_BYTES = 2 * 1024 * 1024
const val VALUES_MAX_CHARS = 1024 * 1024

/** An installed script. `off` are the profiles it is switched off in. */
data class UserScript(
    val id: String,
    val meta: ScriptMeta,
    val source: String,
    /** The @require files, joined, run before the script in its scope. */
    val required: String,
    val enabled: Boolean,
    val off: Set<String>,
    /** Where it was installed from (the page's address), or "" when pasted. */
    val sourceUrl: String,
    /** The @resource files, from [UserscriptJs.resources]; "" for none. */
    val resources: String = "",
)

/** Writes the JavaScript the page runs: one source per script, so a script that does not parse never takes another down. */
object UserscriptJs {
    fun jsString(s: String): String = buildString {
        append('"')
        for (c in s) when {
            c == '"' -> append("\\\"")
            c == '\\' -> append("\\\\")
            c == '\n' -> append("\\n")
            c == '\r' -> append("\\r")
            c == '\t' -> append("\\t")
            c < ' ' || c == '\u2028' || c == '\u2029' || c == '<' -> append("\\u%04x".format(c.code))
            else -> append(c)
        }
        append('"')
    }

    private fun jsList(l: List<String>) = l.joinToString(",", "[", "]") { jsString(it) }

    private fun rxList(l: List<Rx>) = l.joinToString(",", "[", "]") { "rx(" + jsString(it.source) + "," + jsString(it.flags) + ")" }

    /** The @resource files as the JavaScript list the page gets: (name, type, base64). */
    fun resources(files: List<Triple<String, String, String>>): String =
        if (files.isEmpty()) "" else files.joinToString(",", "[", "]") { (name, type, data) -> jsList(listOf(name, type, data)) }

    /** What a script can be given; `GM_x` and `GM.x` forms are both ways of asking for the same thing. */
    private val PARAMS = listOf(
        "unsafeWindow", "GM", "GM_info", "GM_addStyle", "GM_getValue", "GM_setValue", "GM_deleteValue", "GM_listValues",
        "GM_openInTab", "GM_xmlhttpRequest", "GM_log", "GM_registerMenuCommand", "GM_unregisterMenuCommand", "GM_setClipboard",
        "GM_getResourceText", "GM_getResourceURL",
    )

    private val PRELUDE = """
var NAME=__NAME__,TOK=__TOK__,MKEY=__MKEY__,MENU=NAME+'m';
var P=location.protocol;if(P!=='http:'&&P!=='https:')return;
var topWin;try{topWin=window.top===window;}catch(e){topWin=false;}
var url=location.href.split('#')[0];
var B=null;try{B=window[NAME]||null;}catch(e){}
var F=typeof window.fetch==='function'?window.fetch.bind(window):null;
function bridge(){if(!B){try{B=window[NAME]||null;}catch(e){}}return B;}
function rx(s,f){try{return new RegExp(s,f);}catch(e){return null;}}
function any(l){for(var i=0;i<l.length;i++){if(l[i]&&l[i].test(url))return true;}return false;}
function ready(fn){if(document.readyState!=='loading')fn();else{var h=function(){document.removeEventListener('DOMContentLoaded',h);fn();};document.addEventListener('DOMContentLoaded',h);}}
function mk(info,g,res){
  var mem={};
  function file(n){for(var i=0;i<res.length;i++){if(res[i][0]===String(n))return res[i];}throw new Error('there is no @resource '+n);}
  function resText(n){var b=atob(file(n)[2]),a=new Uint8Array(b.length);for(var i=0;i<b.length;i++)a[i]=b.charCodeAt(i);return new TextDecoder().decode(a);}
  function resUrl(n){var f=file(n);return 'data:'+f[1]+';base64,'+f[2];}
  // The commands of every script on the page, for wisp's menu. Only who has the key, wisp and the scripts, can use them.
  var menu=null;
  if(topWin&&MKEY&&(g.GM_registerMenuCommand||g.GM_unregisterMenuCommand||g['GM.registerMenuCommand'])){
    if(!window[MENU]){(function(){var all={},n=0,key=MKEY;Object.defineProperty(window,MENU,{value:function(k,what,a,b,c,d,e){
      if(k!==key)return;var i,m;
      if(what==='list'){var out='';for(i in all){m=all[i];out+=(out?',':'')+'['+i+','+JSON.stringify(m.script)+','+JSON.stringify(m.text)+']';}return '['+out+']';}
      if(what==='run'){m=all[a];if(m){try{m.run();}catch(e){console.error(e);}}return;}
      var at=0;for(i in all){if(all[i].uuid===a&&all[i].id===b)at=+i;}
      if(what==='del'){if(at)delete all[at];return;}
      all[at||++n]={uuid:a,id:b,script:e,text:String(c).slice(0,100),run:d};
    }});})();}
    menu=window[MENU];
  }
  var own=0;
  function register(text,fn,o){var id=o&&typeof o==='object'&&o.id!=null?o.id:++own;if(menu)menu(MKEY,'add',info.script.uuid,id,text,fn,info.script.name);return id;}
  function unregister(id){if(menu)menu(MKEY,'del',info.script.uuid,id);}
  function getV(k,d){var r=null;try{var b=bridge();r=b?b.get(TOK,String(k)):(Object.prototype.hasOwnProperty.call(mem,k)?mem[k]:null);}catch(e){r=null;}
    if(r==null)return d;try{return JSON.parse(r);}catch(e){return d;}}
  function setV(k,v){var j;try{j=JSON.stringify(v);}catch(e){return;}
    if(j===undefined){delV(k);return;}
    var b=bridge();if(b){if(!b.set(TOK,String(k),j))console.warn('wisp: userscript value not saved (over 1 MB)');}else mem[k]=j;}
  function delV(k){var b=bridge();if(b)b.del(TOK,String(k));else delete mem[k];}
  function listV(){var b=bridge();if(b){try{return JSON.parse(b.keys(TOK));}catch(e){return [];}}return Object.keys(mem);}
  function addStyle(css){var s=document.createElement('style');s.textContent=String(css);
    var h=document.head||document.documentElement;
    if(h)h.appendChild(s);else{var mo=new MutationObserver(function(){var h2=document.head||document.documentElement;if(h2){mo.disconnect();h2.appendChild(s);}});mo.observe(document,{childList:true});}
    return s;}
  function openTab(u){var abs=String(new URL(String(u),location.href));var b=bridge();if(b)b.open(TOK,abs);else window.open(abs);return {close:function(){},closed:false,onclose:null};}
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
    if(d.timeout>0)timer=setTimeout(function(){if(!done){if(ctl)ctl.abort();fail('ontimeout','timeout');}},d.timeout);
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
    return {abort:function(){if(ctl)ctl.abort();fail('onabort','abort');}};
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
""".trimIndent()

    private fun grantMap(grants: List<String>) = grants.joinToString(",", "{", "}") { jsString(it) + ":true" }

    /** The JavaScript for one script. It checks the page's address itself, so the same text can be installed in every frame. */
    fun script(s: UserScript, token: String, bridgeName: String, menuKey: String = ""): String {
        val m = s.meta
        val info = "{script:{name:" + jsString(m.name) + ",namespace:" + jsString(m.namespace) + ",version:" + jsString(m.version) +
            ",description:" + jsString(m.description) + ",matches:" + jsList(m.matches) + ",includes:" + jsList(m.includes) +
            ",excludes:" + jsList(m.excludes) + ",excludeMatches:" + jsList(m.excludeMatches) + ",grant:" + jsList(m.grants) +
            ",runAt:" + jsString(m.runAt) + ",noframes:" + m.noFrames + ",uuid:" + jsString(s.id) + "}" +
            ",scriptMetaStr:" + jsString(m.block) + ",scriptHandler:\"wisp\",version:\"1\",injectInto:\"page\"}"
        val start = when (m.runAt) {
            "document-start" -> "go();"
            "document-body" -> "if(document.body)go();else{var mo=new MutationObserver(function(){if(document.body){mo.disconnect();go();}});mo.observe(document,{childList:true,subtree:true});}"
            "document-idle" -> "ready(function(){setTimeout(go,0);});"
            else -> "ready(go);"
        }
        val prelude = PRELUDE.replace("__NAME__", jsString(bridgeName)).replace("__TOK__", jsString(token)).replace("__MKEY__", jsString(menuKey))
        return "(function(){\n" + prelude + "\n" +
            (if (m.noFrames) "if(!topWin)return;\n" else "") +
            "var inc=" + rxList(m.includeRx()) + ",exc=" + rxList(m.excludeRx()) + ";\n" +
            "if(any(exc)||!any(inc))return;\n" +
            "var api=mk(" + info + "," + grantMap(m.grants) + "," + s.resources.ifEmpty { "[]" } + ");\n" +
            "var names=" + jsList(PARAMS) + ";\n" +
            "function run(" + PARAMS.joinToString(",") + "){\n" + s.required + (if (s.required.isNotEmpty()) "\n;\n" else "") + s.source + "\n}\n" +
            "function go(){try{run.apply(window,names.map(function(n){return api[n];}));}catch(e){console.error('wisp userscript '+" + jsString(m.name) + "+':',e);}}\n" +
            start + "\n})();\n"
    }
}
