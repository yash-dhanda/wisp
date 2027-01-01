const Z=ZONE,RD=Intl.DateTimeFormat;
new RD('en-US',{timeZone:Z});
const fmt=new RD('en-US',{timeZone:Z,hourCycle:'h23',year:'numeric',month:'numeric',day:'numeric',hour:'numeric',minute:'numeric',second:'numeric',weekday:'short'});
const nm=new RD('en-US',{timeZone:Z,timeZoneName:'long'});
const WD={Sun:0,Mon:1,Tue:2,Wed:3,Thu:4,Fri:5,Sat:6},DAY=['Sun','Mon','Tue','Wed','Thu','Fri','Sat'];
const MON=['Jan','Feb','Mar','Apr','May','Jun','Jul','Aug','Sep','Oct','Nov','Dec'];
const parts=t=>{const o={};for(const p of fmt.formatToParts(t))o[p.type]=p.value;return o};
const off=t=>{const p=parts(t);return Math.round((Date.UTC(+p.year,+p.month-1,+p.day,+p.hour%24,+p.minute,+p.second)-Math.floor(t/1000)*1000)/60000)};
const DP=Date.prototype,gt=DP.getTime;
const lg=(k,fn)=>repl(DP,k,function(){const t=gt.call(this);return isNaN(t)?NaN:fn(parts(t))});
lg('getFullYear',p=>+p.year);lg('getMonth',p=>+p.month-1);lg('getDate',p=>+p.day);lg('getDay',p=>WD[p.weekday]);
lg('getHours',p=>+p.hour%24);lg('getMinutes',p=>+p.minute);lg('getSeconds',p=>+p.second);
repl(DP,'getTimezoneOffset',function(){const t=gt.call(this);return isNaN(t)?NaN:0-off(t)});
const pad=(n,w=2)=>String(n).padStart(w,'0');
const gmt=t=>{const m=off(t),a=Math.abs(m);return 'GMT'+(m<0?'-':'+')+pad(Math.floor(a/60))+pad(a%60)};
const zname=t=>{for(const p of nm.formatToParts(t))if(p.type==='timeZoneName')return p.value;return Z};
const dstr=p=>DAY[WD[p.weekday]]+' '+MON[+p.month-1]+' '+pad(p.day)+' '+pad(p.year,4);
const tstr=(p,t)=>pad(+p.hour%24)+':'+pad(p.minute)+':'+pad(p.second)+' '+gmt(t)+' ('+zname(t)+')';
const str=(k,f)=>repl(DP,k,function(){const t=gt.call(this);return isNaN(t)?'Invalid Date':f(parts(t),t)});
str('toString',(p,t)=>dstr(p)+' '+tstr(p,t));str('toDateString',p=>dstr(p));str('toTimeString',(p,t)=>tstr(p,t));
for(const k of ['toLocaleString','toLocaleDateString','toLocaleTimeString']){const o=DP[k];repl(DP,k,function(l,opt){opt=Object.assign({},opt);if(opt.timeZone===undefined)opt.timeZone=Z;return o.call(this,l,opt)})}
const N=function DateTimeFormat(l,o){o=Object.assign({},o);if(o.timeZone===undefined)o.timeZone=Z;return new.target?Reflect.construct(RD,[l,o],new.target):RD(l,o)};
N.prototype=RD.prototype;
try{Object.defineProperty(RD.prototype,'constructor',{value:N,writable:true,configurable:true})}catch(e){}
N.supportedLocalesOf=RD.supportedLocalesOf;
mask(N,RD);Intl.DateTimeFormat=N;
