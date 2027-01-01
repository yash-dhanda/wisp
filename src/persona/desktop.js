def(Navigator.prototype,'platform',PLATFORM);
def(Navigator.prototype,'maxTouchPoints',0);
try{Object.defineProperty(window,'devicePixelRatio',{get:getter('devicePixelRatio',1),configurable:true,enumerable:true})}catch(e){}
for(const k of ['TouchEvent','Touch','TouchList'])try{delete window[k]}catch(e){}
for(const o of [window,Window.prototype,Document.prototype,HTMLElement.prototype])for(const k of ['ontouchstart','ontouchend','ontouchmove','ontouchcancel'])try{delete o[k]}catch(e){}
if(window.NetworkInformation)def(NetworkInformation.prototype,'type',undefined);
for(const n of ['WebGLRenderingContext','WebGL2RenderingContext']){
  const P=window[n]&&window[n].prototype;if(!P)continue;
  const o=P.getParameter;
  repl(P,'getParameter',function(p){if(p===37445)return VENDOR;if(p===37446)return RENDERER;return o.apply(this,arguments)});
}
