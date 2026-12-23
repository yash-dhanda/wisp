package app.wisp

import java.io.File
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * The start script in a real Chrome, on a page that tries to get round it. The script runs in the page only, never by itself in
 * an inner frame: that is how it is in WebView at the moment a page makes a frame.
 */
class FramesTest {
    private val seed = ByteArray(16) { (it * 7 + 3).toByte() }

    /** CHROME names one that is installed elsewhere. */
    private fun chrome() = listOf(
        System.getenv("CHROME").orEmpty(),
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
    ).firstOrNull { File(it).canExecute() }

    /** What the page reported. */
    private fun run(script: String, page: String): String {
        val chrome = chrome(); assumeTrue("Chrome is not installed", chrome != null)
        assertEquals("the script fits in a script tag", false, script.contains("</script", true))
        val dir = Files.createTempDirectory("wisp-frames").toFile()
        try {
            val f = File(dir, "page.html").apply { writeText("<!doctype html><script>$script</script>$page") }
            val out = File(dir, "out.html")
            val p = ProcessBuilder(chrome, "--headless=new", "--disable-gpu", "--no-first-run", "--disable-extensions", "--disable-background-networking", "--user-data-dir=${dir.path}/chrome", "--virtual-time-budget=4000", "--dump-dom", f.toURI().toString())
                .redirectOutput(out).redirectError(File(dir, "err.txt")).start()
            val end = System.nanoTime() + 40_000_000_000 // Chrome may stay open after it has answered
            while (p.isAlive && "</html>" !in out.readText() && System.nanoTime() < end) Thread.sleep(50)
            p.destroy(); if (!p.waitFor(5, TimeUnit.SECONDS)) { p.destroyForcibly(); p.waitFor() }
            val dom = out.readText()
            return Regex("data-said=\"([^\"]*)\"").find(dom)?.groupValues?.get(1) ?: error("the page said nothing: ${dom.take(600)} ${File(dir, "err.txt").readText().takeLast(600)}")
        } finally { dir.deleteRecursively() }
    }
    private fun probe(script: String, open: String) = run(script, Probe.page(open, "http://127.0.0.1:9/", "document.body.dataset.said=t"))
        .split(" | ").filter { it.isNotEmpty() && it != "srcdoc" } // WebView runs the script itself in a frame that loads something

    private fun script(look: Look, proxied: Boolean) = Frames.script(Fingerprint.script(seed, Persona.isDesktop(look.ua)) + Persona.script(look, seed, proxied), Persona.noRtc(look, proxied))

    @Test fun aPageFindsNoWebRtcInAnyFrame() {
        assertEquals(emptyList<String>(), probe(script(Look(), true), Probe.RTC))
        assertEquals(emptyList<String>(), probe(script(Look(rtc = "off", ua = "windows", tz = "Asia/Kolkata", lang = "de-DE"), false), Probe.RTC))
    }

    /** The probe itself works: it finds WebRTC where nothing takes it away. */
    @Test fun withoutAProxyWebRtcStays() {
        val found = probe(script(Look(), false), Probe.RTC)
        assertTrue(found.toString(), "top" in found && "contentWindow" in found && "document.write" in found)
    }

    @Test fun aFrameLooksLikeTheSameDevice() {
        val as_ = Look(ua = "windows", tz = "Asia/Kolkata", lang = "de-DE")
        assertEquals(emptyList<String>(), probe(script(as_, true), Probe.LOOK))
        assertEquals("only frames that still load, reached by number or name", emptyList<String>(), probe(script(as_, false), Probe.LOOK).filter { "loading" !in it && it !in setOf("frames of a frame", "javascript:", "shadow javascript:") })
    }

    /** A page, and a frame that kept its empty page's window for the page it loaded, are changed once, not twice: twice would undo the noise. */
    @Test fun theScriptRunsOncePerWindow() {
        val s = script(Look(), true)
        val read = "(()=>{const c=document.createElement('canvas');c.width=60;c.height=20;const g=c.getContext('2d');g.fillStyle='#777';g.fillRect(0,0,60,20);return c.toDataURL()})()"
        val page = { n: Int -> "<body><script>${s.repeat(n - 1)};document.body.dataset.said=$read</script>" }
        val once = run(s, page(1))
        assertEquals(once, run(s, page(2)))
        assertNotEquals(once, run("0", page(1)))
    }

    /** What pages do all day still works, and the changed functions look like Chrome's own. */
    @Test fun ordinaryPagesWork() {
        val page = """<body><div id=d></div><script>
const d=document.getElementById('d'),bad=[],is=(n,a,b)=>{if(a!==b)bad.push(n+': '+a)};
const p=document.createElement('p');is('appendChild',d.appendChild(p),p);is('insertBefore',d.insertBefore(document.createTextNode('x'),p).data,'x');is('append',d.append('y','z'),undefined);
d.innerHTML='<b>1</b><i>2</i>';is('innerHTML',d.innerHTML,'<b>1</b><i>2</i>');d.firstChild.outerHTML='<u>3</u>';is('outerHTML',d.innerHTML,'<u>3</u><i>2</i>');
d.insertAdjacentHTML('beforeend','<s>4</s>');is('children',d.children.length,3);try{d.appendChild(1);bad.push('no error')}catch(e){is('error',e.name,'TypeError')}
document.write('<em id=w1>5</em>','<em id=w2>6</em>');document.writeln('<iframe id=wf></iframe><em id=w3>7</em>');is('write',[...document.querySelectorAll('em')].map(e=>e.textContent).join(''),'567');
const f=document.createElement('iframe');d.appendChild(f);f.contentDocument.body.innerHTML='<p>in';is('frame body',f.contentDocument.querySelector('p').textContent,'in');is('same window',f.contentWindow,f.contentDocument.defaultView);is('empty',document.createElement('iframe').contentWindow,null);
f.contentWindow.eval('var q=1+1');is('eval',f.contentWindow.q,2);
const r=d.attachShadow({mode:'open'});is('shadow',d.shadowRoot,r);r.innerHTML='<slot></slot>';is('shadow html',r.innerHTML,'<slot></slot>');
for(const [n,x] of [['appendChild',Node.prototype.appendChild],['write',Document.prototype.write],['open',window.open],['attachShadow',Element.prototype.attachShadow],['toString',Function.prototype.toString]]){is(n+' text',x.toString(),'function '+n+'() { [native code] }');is(n+' name',x.name,n);is(n+' prototype','prototype' in x,false)}
const g=Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype,'contentWindow').get;is('getter text',g.toString(),'function get contentWindow() { [native code] }');is('getter name',g.name,'get contentWindow');
// A frame that was put in without its address for a moment: the page sees one load, of the right page, and its address all along.
const N=history.length,g1=document.createElement('iframe');let loads='';g1.src='data:text/html,x';g1.onload=()=>{loads+='L'};d.append(g1);is('src',g1.getAttribute('src'),'data:text/html,x');is('no early load',loads,'');
const g2=document.createElement('iframe');g2.srcdoc='<p id=q>doc';let doc='';g2.onload=()=>{doc=g2.contentDocument.getElementById('q').textContent};d.append(g2);
const g3=document.createElement('iframe');g3.src='about:blank';d.append(g3);g3.contentDocument.write('<p id=q>kept');g3.contentDocument.close();
const g4=document.createElement('iframe');g4.src='data:text/html,y';d.append(g4,document.createElement('p'));is('detached src',(()=>{const e=document.createElement('div'),f=document.createElement('iframe');f.src='data:,z';e.append(f);return f.getAttribute('src')})(),'data:,z');
window.ran=0;const e1=document.createElement('div');document.body.append(e1);e1.innerHTML='<iframe srcdoc="<p>1"></iframe><script>ran++<\/script><noscript><iframe src="data:,gtm"></iframe></noscript><b>b</b>';
is('script in innerHTML',ran,0);is('noscript stays text',e1.querySelectorAll('noscript iframe').length,0);is('frames of innerHTML',e1.querySelectorAll('iframe').length,1);is('its srcdoc',e1.firstChild.getAttribute('srcdoc'),'<p>1');is('rest of innerHTML',e1.lastChild.outerHTML,'<b>b</b>');
const tb=document.createElement('table');document.body.append(tb);tb.innerHTML='<tbody><tr><td><iframe></iframe>c</td></tr></tbody>';is('table html',tb.rows.length+tb.rows[0].cells[0].textContent,'1c');
document.write('<iframe srcdoc="a>b"></iframe><script>window.wrote="1>0"<\/script><i id=wi title="x>y">z</i>');is('written',window.wrote+document.getElementById('wi').title,'1>0x>y');is('written srcdoc',document.getElementById('wi').parentNode.querySelector('iframe[srcdoc="a>b"]')!==null,true);
is('arity',[Node.prototype.appendChild.length,Node.prototype.insertBefore.length,window.open.length,Element.prototype.insertAdjacentHTML.length].join(),'1,2,0,2');
is('keys',Object.keys(window).filter(k=>/^(K|W|met|dress|sweep)/.test(k)).join(),'');
setTimeout(()=>{is('one load',loads,'L');is('srcdoc page',doc,'doc');is('about:blank',g3.contentDocument.getElementById('q').textContent,'kept');is('history',history.length,N);
const t0=performance.now();for(let i=0;i<20000;i++)d.appendChild(p);const ms=performance.now()-t0;if(ms>400)bad.push('slow '+ms);
document.body.dataset.said=bad.join(' | ')},500)</script>"""
        for (proxied in listOf(true, false)) assertEquals("", run(script(Look(), proxied), page))
    }
}
