package app.wisp

import java.security.SecureRandom

/**
 * Takes a profile's start script into the empty frames a page makes. WebView runs a start script in every document that loads, but
 * a new <iframe> holds an empty document at once, and the page that made it can use that one before WebView has told the frame of
 * any script. There a site found what the script had taken away (WebRTC, which goes round a proxy) and the phone's real look.
 * So the script of the page itself runs in such a frame, in the moment it appears, and again in the frames of that frame.
 *
 * `strict` (WebRTC must be gone) also covers a frame that is still loading and is reached by its number or name (`frames[0]`):
 * nothing tells of those, so everything that can add one looks for them. shortcut: one written as HTML inside a closed
 * declarative shadow root, with a javascript: address, is not found.
 */
object Frames {
    fun script(inner: String, strict: Boolean, key: String = newKey()): String {
        val all = "try{$inner}catch(e){}(()=>{$HOOKS${if (strict) STRICT else ""}watch()})();"
        // `with` makes every global name in the script (Navigator, Date, document...) mean the frame's own. What it puts in place are
        // still functions of this page: `book` keeps what each says its source is, for all frames, and `names` hands them to the frame.
        return """(()=>{const K='$key',met=new WeakMap(),book=new WeakMap();
const names=w=>function(){return{has:f=>book.has(f),get:f=>book.get(f),set:(f,v)=>{book.set(f,v);if(w!==window)Object.setPrototypeOf(f,w.Function.prototype)}}};
const dressed=w=>{try{return w.Function.prototype.toString.call(K)===K}catch(e){return false}};
const dress=(w,again)=>{if(!w||(!again&&met.has(w)))return;try{const d=w.document;if(met.get(w)===d)return;met.set(w,d);if(dressed(w))return;with(w)((K,dress,WeakMap)=>{$all})(K,dress,names(w))}catch(e){met.set(w,null)}};
if(dressed(window))return;((WeakMap)=>{$all})(names(window))})();"""
    }

    /** What a dressed window answers to. Pages cannot know it. */
    private fun newKey() = ByteArray(12).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }

    private const val HOOKS = """
const W=window,call=Reflect.apply,D=Object.getOwnPropertyDescriptor,ts=Function.prototype.toString,own=new WeakMap(),inner=[];
const watch=()=>{const d=W.document;d.addEventListener('load',loaded,true);if(more)more(d)};
const loaded=e=>{const t=e.target;if(t&&isFrame(t))at(t)};
const isFrame=n=>/^(iframe|frame|object)$/i.test(n.localName);
const at=n=>{for(const g of inner)try{dress(call(g,n,[]),true);return}catch(e){}};
let more=null;
const t={toString(){'use strict';if(this===K){watch();return K}return own.has(this)?own.get(this):call(ts,this,[])}}.toString;
own.set(t,'function toString() { [native code] }');Function.prototype.toString=t;
const mask=(f,o)=>{own.set(f,call(ts,o,[]));return f};
const put=(P,k,d)=>{try{Object.defineProperty(P,k,d)}catch(e){}};
const method=(P,k,then)=>{const d=P&&D(P,k),o=d&&d.value;if(typeof o!=='function')return;const m={[k](...a){const r=call(o,this,a);then(r);return r}}[k];put(m,'length',{value:o.length,configurable:true});put(P,k,{...d,value:mask(m,o)})};
for(const n of ['HTMLIFrameElement','HTMLFrameElement','HTMLObjectElement'])for(const k of ['contentWindow','contentDocument']){
  const P=W[n]&&W[n].prototype,d=P&&D(P,k),g=d&&d.get;if(!g)continue;
  const f=D({get [k](){const r=call(g,this,[]);if(r)dress(k==='contentWindow'?r:r.defaultView,true);return r}},k).get;
  if(k==='contentWindow')inner.push(g);
  put(P,k,{...d,get:mask(f,g)});
}
method(W,'open',r=>{if(r)dress(r,true)});
method(Document.prototype,'open',watch);
"""

    private const val STRICT = """
const len=D(W,'length'),count=()=>len&&len.get?call(len.get,W,[]):W.length;
const sweep=()=>{for(let i=0,n=count();i<n;i++)dress(W[i])};
const seen=new MutationObserver(sweep),dark=new MutationObserver(l=>{for(const m of l)for(const n of m.addedNodes)if(n.nodeType===1){if(isFrame(n))at(n);else for(const f of n.querySelectorAll('iframe,frame,object'))at(f)}});
const deep={childList:true,subtree:true};
more=d=>seen.observe(d,deep);
const proto=n=>W[n]&&W[n].prototype;
for(const [n,ks] of Object.entries({
  Node:'appendChild insertBefore replaceChild',
  Element:'append prepend after before replaceWith replaceChildren insertAdjacentElement insertAdjacentHTML setHTMLUnsafe moveBefore',
  CharacterData:'after before replaceWith',DocumentType:'after before replaceWith',DocumentFragment:'append prepend replaceChildren moveBefore',
  Document:'append prepend replaceChildren moveBefore execCommand',Range:'insertNode surroundContents',ShadowRoot:'setHTMLUnsafe',
}))for(const k of ks.split(' '))method(proto(n),k,sweep);
method(proto('Element'),'attachShadow',r=>dark.observe(r,deep));
for(const [n,k] of [['Element','innerHTML'],['Element','outerHTML'],['ShadowRoot','innerHTML']]){
  const P=proto(n),d=P&&D(P,k),s=d&&d.set;if(!s)continue;
  put(P,k,{...d,set:mask(D({set [k](v){call(s,this,[v]);sweep()}},k).set,s)});
}
// Scripts in written HTML run at once, so it is written frame by frame.
const write=D(Document.prototype,'write').value;
for(const k of ['write','writeln']){
  const d=D(Document.prototype,k),o=d.value;
  const m={[k](...a){
    if(a.every(x=>typeof x==='string')&&/<(iframe|frame|object|embed)\b/i.test(a.join('')))for(const p of (a.join('')+(k==='writeln'?'\n':'')).split(/(?<=<\/iframe\s*>|<(?:frame|object|embed)\b[^>]*>)/i)){call(write,this,[p]);sweep()}
    else{call(o,this,a);sweep()}
    watch();
  }}[k];
  put(m,'length',{value:o.length,configurable:true});put(Document.prototype,k,{...d,value:mask(m,o)});
}
"""
}
