const names=['PDF Viewer','Chrome PDF Viewer','Chromium PDF Viewer','Microsoft Edge PDF Viewer','WebKit built-in PDF'];
const mt=[['application/pdf','pdf','Portable Document Format'],['text/pdf','pdf','Portable Document Format']];
const P=window.Plugin?Plugin.prototype:Object.prototype,M=window.MimeType?MimeType.prototype:Object.prototype;
const mimes=mt.map(([type,suffixes,description])=>Object.setPrototypeOf({type,suffixes,description,enabledPlugin:null},M));
const plugins=names.map(name=>{const p=Object.setPrototypeOf({name,filename:'internal-pdf-viewer',description:'Portable Document Format',length:2,0:mimes[0],1:mimes[1]},P);return p});
mimes.forEach(m=>{m.enabledPlugin=plugins[0]});
const arr=(list,proto,key)=>{const a=Object.setPrototypeOf({length:list.length},proto);list.forEach((x,i)=>{a[i]=x;a[x[key]]=x});return a};
const PA=window.PluginArray?PluginArray.prototype:Object.prototype,MA=window.MimeTypeArray?MimeTypeArray.prototype:Object.prototype;
const pa=arr(plugins,PA,'name'),ma=arr(mimes,MA,'type');
for(const [a,list] of [[pa,plugins],[ma,mimes]]){
  Object.defineProperty(a,'item',{value:function item(i){return list[i]||null}});
  Object.defineProperty(a,'namedItem',{value:function namedItem(n){return list.find(x=>(x.name||x.type)===n)||null}});
  Object.defineProperty(a,Symbol.iterator,{value:function(){return list[Symbol.iterator]()}});
}
def(Navigator.prototype,'plugins',pa);def(Navigator.prototype,'mimeTypes',ma);def(Navigator.prototype,'pdfViewerEnabled',true);
