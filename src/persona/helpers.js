const ts=Function.prototype.toString,fake=new WeakMap();
const mask=(f,orig)=>{try{fake.set(f,typeof orig==='string'?orig:ts.call(orig))}catch(e){}return f};
try{const t=function toString(){return fake.has(this)?fake.get(this):ts.call(this)};fake.set(t,'function toString() { [native code] }');Function.prototype.toString=t}catch(e){}
// A native accessor is called "get x", a native method has no .prototype: copy both, or the wrapper shows.
const getter=(k,v)=>mask({['get '+k]:()=>v}['get '+k],'function get '+k+'() { [native code] }');
const def=(o,k,v)=>{try{Object.defineProperty(o,k,{get:getter(k,v),configurable:true,enumerable:true})}catch(e){}};
const repl=(o,k,f)=>{const orig=o[k];const m={[k](...a){return f.apply(this,a)}}[k];try{Object.defineProperty(m,'length',{value:orig.length})}catch(e){}o[k]=mask(m,orig)};
