package app.wisp

import java.security.SecureRandom

/**
 * Takes a profile's start script into the empty frames a page makes. WebView runs a start script in every document that loads, but
 * a new <iframe> holds an empty document at once, and the page that made it can use that one before WebView has told the frame of
 * any script. There a site found what the script had taken away (WebRTC, which goes round a proxy) and the phone's real look.
 * So the script of the page itself runs in such a frame, in the moment it appears, and again in the frames of that frame.
 *
 * `strict` (WebRTC must be gone) also covers a frame that is still loading and is reached by its number or name (`frames[0]`).
 * Page code can run before the call that adds a frame returns: a script or a custom element added with it. So a frame goes in
 * without its address. Its empty page then loads inside that call, the load event dresses it, and the address is put back.
 *
 * shortcut: a frame with a javascript: address, written in the page's own HTML inside a declarative shadow root, is not found.
 * Nothing in a page tells of it. Closing that needs a WebView that runs start scripts in empty frames by itself.
 */
object Frames {
    fun script(inner: String, strict: Boolean, key: String = newKey()): String {
        val all = "try{$inner}catch(e){}(()=>{$HOOKS${if (strict) STRICT else ""}})();"
        // `with` makes every global name in the script (Navigator, Date, document...) mean the frame's own. What it puts in place are
        // still functions of this page: `book` keeps what each says its source is, for all frames, and `names` hands them to the frame.
        return """(()=>{const K='$key',strict=$strict;$SHARED
const dressed=w=>{try{return w.Function.prototype.toString.call(K)===K}catch(e){return false}};
const dress=(w,again)=>{
  if(!w||(!again&&call(mGet,met,[w])===null))return;
  let d;try{d=w.document}catch(e){if(e instanceof RE)throw e;call(mSet,met,[w,null]);return}
  if(call(mGet,met,[w])===d)return;
  room(800);
  for(let i=0;i<gone.length;i++)delete w[gone[i]];
  call(mSet,met,[w,d]);
  if(dressed(w))return;
  try{with(w)((K,S,WeakMap)=>{$all})(K,S,names(w))}catch(e){}
};
S.dress=dress;
if(dressed(window))return;((WeakMap)=>{$all})(names(window))})();"""
    }

    /** What a dressed window answers to. Pages cannot know it. */
    private fun newKey() = ByteArray(12).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }

    /**
     * Once per page. It runs later too, when the page may have replaced any built-in, so it takes what it needs now, calls it through
     * `call`, and uses no for-of, spread, array writes or methods on values: a page can change what those do.
     */
    private const val SHARED = """
const call=Reflect.apply,D=Object.getOwnPropertyDescriptor,RE=RangeError,Str=String,setProto=Object.setPrototypeOf;
const G=(C,k)=>{const d=C&&D(C.prototype,k);return d&&d.get},F=(C,k)=>{const d=C&&D(C.prototype,k);return d&&d.value};
const mGet=F(WeakMap,'get'),mSet=F(WeakMap,'set'),mHas=F(WeakMap,'has'),mDel=F(WeakMap,'delete');
const met=new WeakMap(),book=new WeakMap(),held=new WeakMap(),writes=new WeakMap();
const names=w=>function(){return{has:f=>call(mHas,book,[f]),get:f=>call(mGet,book,[f]),set:(f,v)=>{call(mSet,book,[f,v]);if(w!==window)setProto(f,w.Function.prototype)}}};
const gone=strict?Object.getOwnPropertyNames(window).filter(n=>/^(webkit)?RTC/.test(n)):[];
const room=n=>n?room(n-1)+1:0; // Throws while there is still nothing to hide, not halfway: a page may call from the end of its stack.
const kind=G(Node,'nodeType'),local=G(Element,'localName'),space=G(Element,'namespaceURI'),owner=G(Node,'ownerDocument'),view=G(Document,'defaultView'),rootOf=F(Node,'getRootNode'),
  linked=G(Node,'isConnected'),parentOf=G(Node,'parentNode'),first=G(Node,'firstChild'),add=F(Node,'appendChild'),drop=F(Node,'removeChild'),setText=D(Node.prototype,'textContent').set,
  allIn=F(Element,'querySelectorAll'),allInF=F(DocumentFragment,'querySelectorAll'),count=G(NodeList,'length'),near=F(Element,'closest'),
  getA=F(Element,'getAttribute'),setA=F(Element,'setAttribute'),delA=F(Element,'removeAttribute'),listen=F(EventTarget,'addEventListener'),target=G(Event,'target'),stopNow=F(Event,'stopImmediatePropagation'),
  winI=G(HTMLIFrameElement,'contentWindow'),winF=G(HTMLFrameElement,'contentWindow'),winO=G(HTMLObjectElement,'contentWindow'),srcI=G(HTMLIFrameElement,'src'),srcF=G(HTMLFrameElement,'src'),
  hostOf=G(ShadowRoot,'host'),aboveOf=G(Range,'commonAncestorContainer'),len=D(window,'length').get,observe=F(MutationObserver,'observe'),
  getHtml=G(Element,'innerHTML'),setHtml=D(Element.prototype,'innerHTML').set,typeOf=G(Document,'contentType'),makeNS=F(Document,'createElementNS'),makeF=F(Document,'createDocumentFragment'),bring=F(Document,'importNode'),
  exec=F(RegExp,'exec'),find=F(String,'indexOf'),cut=F(String,'slice'),lower=F(String,'toLowerCase');
const nameOf=n=>{try{return call(local,n,[])}catch(e){return ''}};
const viewOf=n=>{const d=call(kind,n,[])===9?n:call(owner,n,[]);return d?call(view,d,[]):null};
const winOf=(f,n)=>call(n==='iframe'?winI:n==='frame'?winF:winO,f,[]);
const sweep=w=>{if(w)for(let i=0,n=call(len,w,[]);i<n;i++)S.dress(w[i])};
const release=f=>{const h=call(mGet,held,[f]);if(!h)return;call(mDel,held,[f]);if(h.doc!==null)call(setA,f,['srcdoc',h.doc]);if(h.src!==null)call(setA,f,['src',h.src])};
const loaded=e=>{
  const f=call(target,e,[]),n=nameOf(f);if(n!=='iframe'&&n!=='frame'&&n!=='object')return;
  if(strict)sweep(viewOf(f));
  S.dress(winOf(f,n),true);
  if(e.isTrusted&&call(mHas,held,[f])){call(stopNow,e,[]);release(f)}
};
const seen=strict&&new MutationObserver(l=>{for(let i=0,w,v;i<l.length;i++)if((v=viewOf(l[i].target))!==w)sweep(w=v)}),deep={childList:true,subtree:true};
const watch=d=>{call(listen,d,['load',loaded,true]);if(strict&&call(kind,d,[])===9)call(observe,seen,[d,deep])};

const framesIn=(n,l)=>{
  let k;if(n===null||typeof n!=='object')return l;try{k=call(kind,n,[])}catch(e){return l}
  if(k!==1&&k!==11)return l;
  const t=nameOf(n);if(t==='iframe'||t==='frame')l={__proto__:null,f:n,next:l};
  const a=call(k===1?allIn:allInF,n,['iframe,frame']);for(let i=0,c=call(count,a,[]);i<c;i++)l={__proto__:null,f:a[i],next:l};
  return l;
};
// Is `n` on the page (1), in a shadow root that is not there yet (2), in an <option> that is not (3), or elsewhere (0)?
const where=n=>{
  if(!viewOf(n))return 0;
  const r=call(rootOf,n,[]),k=call(kind,r,[]);if(k===9)return 1;
  if(k===11){let h;try{h=call(hostOf,r,[])}catch(e){}if(h){watch(r);return call(linked,r,[])?1:2}}
  return call(kind,n,[])===1&&call(near,n,['select,option,optgroup'])?3:0;
};
const spare=strict&&document.createElement('iframe'),inert=strict&&document.implementation.createHTMLDocument('');
const hold=f=>{
  const src=call(getA,f,['src']),u=call(nameOf(f)==='iframe'?srcI:srcF,f,[]);let doc=call(getA,f,['srcdoc']);
  if(doc!==null)try{call(setA,spare,['srcdoc',''])}catch(e){return} // Trusted Types would not let us put it back
  if(doc===null&&(src===null||u===''||u==='about:blank'||call(cut,u,[0,12])==='about:blank#'||call(cut,u,[0,12])==='about:blank?'))return; // loads at once by itself
  call(mSet,held,[f,{__proto__:null,src,doc}]);call(delA,f,['srcdoc']);call(delA,f,['src']);
};
const putIn=(o,t,a,l=null)=>{
  for(let i=0;i<a.length;i++)l=framesIn(a[i],l);
  if(!l)return call(o,t,a);
  let at=t;try{call(kind,t,[])}catch(e){at=call(aboveOf,t,[])}
  const w=viewOf(at),spot=where(at);room(800);
  if(spot===3){ // `select[0]=option` cannot be watched, and nobody sees a frame in there: it stays out.
    for(let x=l,p;x;x=x.next)if(p=call(parentOf,x.f,[]))call(drop,p,[x.f]);
    for(let i=0,n;i<a.length;i++)if((n=nameOf(a[i]))==='iframe'||n==='frame')a[i]=call(makeF,document,[]);
    return call(o,t,a);
  }
  if(spot)for(let x=l;x;x=x.next)hold(x.f);
  try{return call(o,t,a)}finally{for(let x=l;x;x=x.next)if(spot===1||winOf(x.f,nameOf(x.f)))release(x.f);sweep(w)}
};

const TT=window.trustedTypes,isT=TT&&F(TrustedTypePolicyFactory,'isHTML'),textT=TT&&F(TrustedHTML,'toString'),policy=TT&&F(TrustedTypePolicyFactory,'createPolicy'),makeT=TT&&F(TrustedTypePolicy,'createHTML');
const trusted=v=>!!TT&&call(isT,TT,[v]),textOf=v=>trusted(v)?call(textT,v,[]):Str(v),FR=/<i?frame/i,framed=s=>call(exec,FR,[s])!==null;
// HTML with a frame in it is read in a document that runs nothing, and goes in as nodes.
const read=(c,v,d)=>{
  const f=call(makeF,d,[]);call(setHtml,c,[v]);
  const s=call(allIn,c,['noscript']);for(let i=0;i<call(count,s,[]);i++)call(setText,s[i],[call(getHtml,s[i],[])]); // text, where scripts run
  for(let n;(n=call(first,c,[]));){call(drop,c,[n]);call(add,f,[call(bring,d,[n,true])])}
  return f;
};
const html=(o,t,a,i,by,inside)=>{
  const v=trusted(a[i])?a[i]:a[i]=a[i]===null&&!i?'':Str(a[i]);
  if(!framed(textOf(v))||!by)return call(o,t,a);
  const d=call(owner,t,[]),spot=where(t);let c=inside?t:call(parentOf,t,[]);
  if(!spot||!c||call(kind,c,[])===9||call(typeOf,d,[])!=='text/html'){const r=call(o,t,a);sweep(viewOf(t));return r}
  if(call(kind,c,[])===11){try{c=call(hostOf,c,[])}catch(e){c=null}}
  const n=c?nameOf(c):'body';if(n==='template'||n==='noscript')return call(o,t,a);
  putIn(by,t,[read(call(makeNS,inert,[c?call(space,c,[]):'http://www.w3.org/1999/xhtml',n==='html'?'body':n]),v,d)]);
};
// Written HTML with a frame in it goes in tag by tag: what follows a frame may be a script. `on` stays, since a tag can come in pieces.
const write=(o,raw,d,a,nl)=>{
  let s='',t=false;for(let i=0;i<a.length;i++){if(trusted(a[i]))t=true;else a[i]=Str(a[i]);s+=textOf(a[i])}
  const st=call(mGet,writes,[d])||{__proto__:null,tail:'',on:false};call(mSet,writes,[d,st]);
  if(framed(st.tail+s))st.on=true;st.tail=call(cut,st.tail+s,[-8]);
  if(!st.on){call(o,d,a);watch(d);return}
  if(nl)s+='\n';room(800);
  let p=null;if(t)try{call(setHtml,call(makeNS,inert,['http://www.w3.org/1999/xhtml','p']),['x'])}catch(e){p=call(policy,TT,['p'+s.length,{__proto__:null,createHTML:x=>x}])}
  for(let i=0,j;i<s.length;i=j){j=call(find,s,['>',i])+1||s.length;const x=call(cut,s,[i,j]);call(raw,d,[p?call(makeT,p,[x]):x]);watch(d);sweep(viewOf(d))}
};
const S={__proto__:null,call,D,room,watch,sweep,viewOf,framesIn,putIn,html,write,framed,textOf,lower,Str,aboveOf,setHtml,setProto,dress:null};
"""

    /** In every window: functions that hand out a frame's window dress it first. */
    private const val HOOKS = """
const W=window,{call,D,watch,dress}=S,ts=Function.prototype.toString,own=new WeakMap();
const t={toString(){'use strict';if(this===K){watch(W.document);return K}return own.has(this)?own.get(this):call(ts,this,[])}}.toString;
own.set(t,'function toString() { [native code] }');Function.prototype.toString=t;
const mask=(f,o)=>{own.set(f,call(ts,o,[]));return f};
const put=(P,k,d)=>{try{S.setProto(d,null);Object.defineProperty(P,k,d)}catch(e){}};
const method=(P,k,run)=>{const d=P&&D(P,k),o=d&&d.value;if(typeof o!=='function')return;const m={[k](...a){return run(o,this,a)}}[k];put(m,'length',{value:o.length,configurable:true});put(P,k,{...d,value:mask(m,o)})};
for(let i=0;i<3;i++)for(let j=0;j<2;j++){
  const C=W[i===0?'HTMLIFrameElement':i===1?'HTMLFrameElement':'HTMLObjectElement'],k=j?'contentDocument':'contentWindow',P=C&&C.prototype,d=P&&D(P,k),g=d&&d.get;if(!g)continue;
  put(P,k,{...d,get:mask(D({get [k](){const r=call(g,this,[]);if(r)dress(j?r.defaultView:r,true);return r}},k).get,g)});
}
method(W,'open',(o,t,a)=>{const r=call(o,t,a);if(r)dress(r,true);return r});
method(Document.prototype,'open',(o,t,a)=>{const r=call(o,t,a);if(r===t)watch(t);else if(r)dress(r,true);return r});
watch(W.document);
"""

    /** In every window without WebRTC: whatever can add a frame. */
    private const val STRICT = """
const P=n=>W[n]&&W[n].prototype,{putIn,html,sweep,viewOf}=S;
const setter=(P,k,run)=>{const d=P&&D(P,k),s=d&&d.set;if(s)put(P,k,{...d,set:mask(D({set [k](v){run(s,this,[v])}},k).set,s)})};
const each=(n,ks)=>{for(let i=0;i<ks.length;i++)method(P(n),ks[i],putIn)};
each('Node',['appendChild','insertBefore','replaceChild']);
each('Element',['append','prepend','after','before','replaceWith','replaceChildren','insertAdjacentElement']);
each('CharacterData',['after','before','replaceWith']);each('DocumentType',['after','before','replaceWith']);
each('DocumentFragment',['append','prepend','replaceChildren']);each('Document',['append','prepend','replaceChildren']);each('Range',['insertNode']);
method(P('Range'),'surroundContents',(o,t,a)=>putIn(o,t,a,S.framesIn(call(S.aboveOf,t,[]),null)));
setter(P('Document'),'body',putIn);setter(P('HTMLTableElement'),'caption',putIn);setter(P('HTMLTableElement'),'tHead',putIn);setter(P('HTMLTableElement'),'tFoot',putIn);
const E=P('Element'),R=P('ShadowRoot'),by=k=>D(E,k).value,rc=by('replaceChildren'),rw=by('replaceWith'),be=by('before'),af=by('after'),pre=by('prepend'),ap=by('append'),rcR=D(P('DocumentFragment'),'replaceChildren').value,setE=D(E,'innerHTML').set,setR=D(R,'innerHTML').set;
setter(E,'innerHTML',(o,t,a)=>html(o,t,a,0,rc,true));setter(R,'innerHTML',(o,t,a)=>html(o,t,a,0,rcR,true));setter(E,'outerHTML',(o,t,a)=>html(o,t,a,0,rw,false));
method(E,'insertAdjacentHTML',(o,t,a)=>{
  if(a.length<2)return call(o,t,a);
  const p=call(S.lower,a[0]=S.Str(a[0]),[]),inside=p==='afterbegin'||p==='beforeend';
  return html(o,t,a,1,p==='beforebegin'?be:p==='afterbegin'?pre:p==='beforeend'?ap:p==='afterend'?af:null,inside);
});
// Frames inside a declarative shadow root would go unseen, so HTML that has frames makes none.
method(E,'setHTMLUnsafe',(o,t,a)=>a.length&&S.framed(S.textOf(a[0]))?html(setE,t,[a[0]],0,rc,true):call(o,t,a));
method(R,'setHTMLUnsafe',(o,t,a)=>a.length&&S.framed(S.textOf(a[0]))?html(setR,t,[a[0]],0,rcR,true):call(o,t,a));
const pd=D(P('DOMParser'),'parseFromString').value,DP=W.DOMParser;
method(W.Document,'parseHTMLUnsafe',(o,t,a)=>a.length&&S.framed(S.textOf(a[0]))?call(pd,new DP(),[a[0],'text/html']):call(o,t,a));
method(E,'attachShadow',(o,t,a)=>{const i=a[0];if(i&&i.clonable)a[0]={...i,clonable:false};const r=call(o,t,a);watch(r);return r});
method(P('Document'),'execCommand',(o,t,a)=>{for(let i=0;i<a.length;i+=2)a[i]=S.Str(a[i]);if(a.length>2&&call(S.lower,a[0],[])==='inserthtml'&&S.framed(a[2]))return false;const r=call(o,t,a);sweep(viewOf(t));return r});
method(E,'moveBefore',(o,t,a)=>{const r=call(o,t,a);sweep(viewOf(t));return r});
const raw=D(P('Document'),'write').value;
method(P('Document'),'write',(o,t,a)=>S.write(o,raw,t,a,false));method(P('Document'),'writeln',(o,t,a)=>S.write(o,raw,t,a,true));
"""
}
