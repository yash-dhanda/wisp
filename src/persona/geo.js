const pos=()=>{
  const c=Object.setPrototypeOf({latitude:LA,longitude:LO,accuracy:1500+Math.floor(Math.random()*500),altitude:null,altitudeAccuracy:null,heading:null,speed:null},window.GeolocationCoordinates?GeolocationCoordinates.prototype:Object.prototype);
  return Object.setPrototypeOf({coords:c,timestamp:Date.now()},window.GeolocationPosition?GeolocationPosition.prototype:Object.prototype);
};
const G=Geolocation.prototype,timers=new Map();let n=0;
repl(G,'getCurrentPosition',function(ok){if(typeof ok!=='function')throw new TypeError("Failed to execute 'getCurrentPosition' on 'Geolocation': 1 argument required, but only 0 present.");setTimeout(()=>ok(pos()),80+Math.random()*220)});
repl(G,'watchPosition',function(ok){if(typeof ok!=='function')throw new TypeError("Failed to execute 'watchPosition' on 'Geolocation': 1 argument required, but only 0 present.");const id=++n;setTimeout(()=>ok(pos()),80+Math.random()*220);timers.set(id,setInterval(()=>ok(pos()),12000));return id});
repl(G,'clearWatch',function(id){clearInterval(timers.get(id));timers.delete(id)});
if(window.Permissions){const q=Permissions.prototype.query;repl(Permissions.prototype,'query',function(d){if(d&&d.name==='geolocation')return Promise.resolve(Object.setPrototypeOf({state:'granted',onchange:null},window.PermissionStatus?PermissionStatus.prototype:Object.prototype));return q.call(this,d)})}
