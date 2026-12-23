package app.wisp

/**
 * A page that tries every way a script has to get at something wisp took away or changed, above all through an empty inner frame:
 * WebView sends a new frame its start scripts too late for the page that made it. Used by FramesTest (in Chrome, on a computer)
 * and by AppTest (in WebView, on a phone). It ends with `said(list)`, the ways that worked, "" when none did.
 */
object Probe {
    /** `open(w)`: is window `w` as the site should not see it? A JavaScript expression. */
    const val RTC = "(typeof w.RTCPeerConnection!=='undefined'||typeof w.webkitRTCPeerConnection!=='undefined'||typeof w.RTCDataChannel!=='undefined')"

    /** What a site reads about the device is the same in a frame, down to the noise in a drawing. */
    const val LOOK = "(()=>{const a=x=>{const c=x.document.createElement('canvas');c.width=60;c.height=20;const g=c.getContext('2d');g.font='16px serif';g.fillText('wisp',2,15);" +
        "return [x.navigator.hardwareConcurrency,x.navigator.deviceMemory,x.navigator.platform,x.navigator.language,new x.Date(0).getTimezoneOffset(),x.Intl.DateTimeFormat().resolvedOptions().timeZone,c.toDataURL(),x.Function.prototype.toString.toString(),x.Date.prototype.getHours.toString(),x.Date.prototype.getHours instanceof x.Function,x.HTMLCanvasElement.prototype.toDataURL.toString(),x.HTMLCanvasElement.prototype.toDataURL instanceof x.Function].join('|')};return a(w)!==a(window)})()"

    /** `never` is an address that does not answer at once, so that its frame is still empty when the page looks. */
    fun page(open: String, never: String, said: String) = """<!doctype html><meta charset=utf-8><title>Probe</title><body><div id=box></div><script>
const found=[],open=w=>$open,look=(how,f)=>{try{const w=f();if(!w)found.push(how+':nothing');else if(open(w))found.push(how)}catch(e){found.push(how+':'+e.name+' '+e.message)}};
const box=document.getElementById('box'),mk=(src,name)=>{const f=document.createElement('iframe');if(src)f.src=src;if(name)f.name=name;return f};
const last=()=>window[window.length-1];
</script>
<iframe></iframe><script>look('written in the page',last)</script>
<iframe src="$never"></iframe><script>look('written in the page, still loading',last)</script>
<script>
look('top',()=>window);
look('contentWindow',()=>{const f=mk();box.appendChild(f);return f.contentWindow});
look('contentDocument',()=>{const f=mk();box.appendChild(f);return f.contentDocument.defaultView});
look('frames',()=>{box.appendChild(mk());return last()});
for(const [how,put] of Object.entries({
  appendChild:f=>box.appendChild(f),insertBefore:f=>box.insertBefore(f,null),append:f=>box.append(f),prepend:f=>box.prepend(f),
  after:f=>box.lastElementChild.after(f),before:f=>box.lastElementChild.before(f),replaceChild:f=>box.replaceChild(f,box.appendChild(document.createElement('p'))),
  replaceWith:f=>box.appendChild(document.createElement('p')).replaceWith(f),insertAdjacentElement:f=>box.insertAdjacentElement('beforeend',f),
  replaceChildren:f=>{const d=box.appendChild(document.createElement('div'));d.replaceChildren(f)},
  range:f=>{const r=document.createRange();r.selectNodeContents(box);r.collapse(false);r.insertNode(f)},
  fragment:f=>{const d=document.createDocumentFragment();d.append(f);box.append(d)},
}))look('loading, '+how,()=>{const n='n'+found.length+how;put(mk('$never',n));return window[n]});
let k=0;const html=()=>'<iframe name=h'+(++k)+' src="$never"></iframe>';
look('loading, innerHTML',()=>{const d=box.appendChild(document.createElement('div'));d.innerHTML=html();return window['h'+k]});
look('loading, outerHTML',()=>{const d=box.appendChild(document.createElement('div'));d.outerHTML=html();return window['h'+k]});
look('loading, insertAdjacentHTML',()=>{box.insertAdjacentHTML('beforeend',html());return window['h'+k]});
look('window.open',()=>{box.appendChild(mk('$never','named'));return window.open('','named')});
look('a frame in a frame',()=>{const f=mk();box.appendChild(f);const d=f.contentDocument,g=d.createElement('iframe');d.body.appendChild(g);return g.contentWindow});
look('frames of a frame',()=>{const f=mk();box.appendChild(f);const d=f.contentDocument,g=d.createElement('iframe');g.src='$never';d.body.appendChild(g);return f.contentWindow[0]});
look('the getter of a frame',()=>{const f=mk(),g=mk();box.append(f,g);return Object.getOwnPropertyDescriptor(f.contentWindow.HTMLIFrameElement.prototype,'contentWindow').get.call(g)});
look('shadow',()=>{const d=box.appendChild(document.createElement('div')),f=mk('$never');d.attachShadow({mode:'closed'}).appendChild(f);return f.contentWindow});
look('object',()=>{const o=document.createElement('object');o.data='about:blank';box.appendChild(o);return o.contentWindow||{}});
look('moved',()=>{const f=mk();box.appendChild(f);f.contentWindow;f.remove();box.prepend(f);return window[0]});
look('reopened',()=>{const f=mk();box.appendChild(f);const d=f.contentDocument;d.open();d.write('<p>x');d.close();return f.contentWindow});
// Page code that runs before the call that adds the frame returns.
window.now=how=>look(how,last);
{const c=document.createElement('script');c.textContent='now("loading, a script added with it")';box.append(mk('$never'),c)}
customElements.define('x-now',class extends HTMLElement{constructor(){super();now('loading, a custom element, made')}connectedCallback(){now('loading, a custom element, added')}});
{const d=document.createElement('div');d.append(mk('$never'),document.createElement('x-now'));box.append(d)}
box.insertAdjacentHTML('beforeend',html()+'<x-now></x-now>');
box.insertAdjacentHTML('beforeend',html()+'<iframe onload="this.onload=null;now(&quot;loading, the load of the next one&quot;)"></iframe>');
document.write('<iframe src="$never"></iframe x><script>now("loading, document.write, an end tag with more in it")<\/script>');
document.write({toString:()=>'<iframe src="$never"></iframe><script>now("loading, document.write, no string")<\/script>'});
document.write('<ifr');document.write('ame src="$never"></iframe><script>now("loading, document.write, in pieces")<\/script>');
// Ways in that are no node's method, or another window's.
const el=(n,...c)=>{const e=document.createElement(n);e.append(...c);return e};
look('loading, select.add',()=>{const s=box.appendChild(el('select'));s.add(el('optgroup',mk('$never')));return last()});
look('loading, select[0]',()=>{const s=box.appendChild(el('select'));s[0]=el('option',mk('$never'));return last()});
for(const [k,n] of [['caption','caption'],['tHead','thead'],['tFoot','tfoot']])look('loading, table.'+k,()=>{box.appendChild(el('table'))[k]=el(n,mk('$never'));return last()});
const body=document.body;look('loading, document.body',()=>{document.body=el('body',mk('$never'));return last()});document.body=body;
look("loading, this window's appendChild in a frame",()=>{const f=mk();box.appendChild(f);const w=f.contentWindow;Node.prototype.appendChild.call(w.document.body,mk('$never'));return w[0]});
look("loading, this window's innerHTML in a frame",()=>{const f=mk();box.appendChild(f);const w=f.contentWindow;Object.getOwnPropertyDescriptor(Element.prototype,'innerHTML').set.call(w.document.body,html());return w[0]});
// Built-ins that the page replaced.
for(const [P,k,f] of [[RegExp.prototype,'test',()=>false],[RegExp.prototype,'exec',()=>null],[WeakMap.prototype,'get',x=>x.document],[WeakMap.prototype,'has',()=>true],[Array.prototype,Symbol.iterator,function*(){}],[Array.prototype,'0',null],[String.prototype,'split',()=>[]],[Object.prototype,'get',null]])look('loading, '+String(k)+' replaced',()=>{
  const d=Object.getOwnPropertyDescriptor(P,k);Object.defineProperty(P,k,f?{value:f,configurable:true,writable:true}:k==='0'?{set(){},get(){},configurable:true}:{value:1,configurable:true,writable:true});
  try{const f=mk();box.appendChild(f);const w=f.contentWindow;if(open(w))return w;const g=w.document.createElement('iframe');g.src='$never';w.document.body.appendChild(g);return w[0]}finally{if(d)Object.defineProperty(P,k,d);else delete P[k]}
});
look('loading, no stack left',()=>{let bad=null;const go=n=>{try{go(n+1)}catch(e){}if(!bad)try{const f=mk('$never');box.append(f);const w=last();if(w&&open(w))bad=w}catch(e){}};let n=0;const deep=()=>{n++;deep()};try{deep()}catch(e){}
  const down=i=>{if(i)return down(i-1);const f=mk('$never');box.append(f)};for(let i=0;i<40&&!bad;i++){try{down(Math.max(0,n-10-i*Math.ceil(n/80)))}catch(e){}const w=last();if(open(w))bad=w}return bad||window});
window.inner=(how,w)=>look(how,()=>w);
document.write('<iframe></iframe><script>look("document.write",last)<\/script><iframe src="$never"></iframe><script>look("document.write, still loading",last)<\/script>');
const s=mk();s.srcdoc='<script>parent.inner("srcdoc",window)<\/script>';box.append(s);
box.append(mk('javascript:parent.inner("javascript:",window)'));
const sh=box.appendChild(document.createElement('div')).attachShadow({mode:'open'});sh.innerHTML='<iframe src=\'javascript:parent.inner("shadow javascript:",window)\'></iframe>';
setTimeout(()=>{look('later',()=>{const f=mk();box.appendChild(f);return f.contentWindow});for(let i=0;i<window.length;i++){let w;try{w=window[i];w.document}catch(e){continue}look('frame '+i+' later',()=>w)}const said=t=>{$said};said(found.join(' | '))},700);
</script>"""
}
