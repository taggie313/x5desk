// Local thumbnail tracking. Search for a patch, never infer a person's identity.
const W=256,H=144,R=9
function patch(gray,x,y,r=R){
 const a=new Float32Array(121)
 let sum=0,sq=0,k=0
 for(let j=-5;j<=5;j++)for(let i=-5;i<=5;i++){
   const v=gray[Math.round(y+j*r/5)*W+Math.round(x+i*r/5)]
   a[k++]=v;sum+=v;sq+=v*v
 }
 const mean=sum/k,sd=Math.sqrt(Math.max(0,sq/k-mean*mean))
 if(!(sd>=5))return null
 for(let j=0;j<k;j++)a[j]=(a[j]-mean)/sd
 return a
}
function match(gray,ref,previous){
 const global=!previous
 const candidates=[]
 const stride=global?3:2
 for(const r of global?[6,R,13]:[previous.r]){
   const [cx,cy]=global?[W/2,H/2]:[previous.x,previous.y]
   const range=global?W:22
   for(let y=Math.max(r,cy-range);y<=Math.min(H-1-r,cy+range);y+=stride)
   for(let x=Math.max(r,cx-range);x<=Math.min(W-1-r,cx+range);x+=stride){
     const p=patch(gray,x,y,r)
     if(!p)continue
     let dot=0
     for(let k=0;k<p.length;k++)dot+=p[k]*ref[k]
     candidates.push({x,y,r,confidence:dot/p.length})
   }
 }
 candidates.sort((a,b)=>b.confidence-a.confidence)
 const m=candidates[0]
 if(!m)return null
 const other=candidates.find(d=>Math.hypot(d.x-m.x,d.y-m.y)>R)
 if(other&&m.confidence-other.confidence<(global?.08:.035))return null
 const cx=m.x,cy=m.y
 for(let y=Math.max(m.r,cy-2);y<=Math.min(H-m.r-1,cy+2);y++)
 for(let x=Math.max(m.r,cx-2);x<=Math.min(W-m.r-1,cx+2);x++){
   const p=patch(gray,x,y,m.r)
   if(!p)continue
   let dot=0
   for(let j=0;j<p.length;j++)dot+=p[j]*ref[j]
   if(dot/p.length>m.confidence){m.x=x;m.y=y;m.confidence=dot/p.length}
 }
 m.confidence=Math.min(1,m.confidence)
 return m.confidence>=(global?.85:.69)?m:null
}
function recenter(base,m,pano,aspect){
 const rad=Math.PI/180,[yaw,pitch,roll,fov]=base.map(a=>a*rad)
 const u=(2*(m.x+.5)/W-1)*Math.tan(fov/2),v=(H-2*(m.y+.5))/W*Math.tan(fov/2)
 const x=u*Math.cos(roll)-v*Math.sin(roll),y=u*Math.sin(roll)+v*Math.cos(roll)
 const p=base.slice()
 if(pano){
   const z=Math.cos(pitch)-y*Math.sin(pitch)
   p[0]=((yaw+Math.atan2(x,z))/rad+540)%360-180
   p[1]=Math.atan2(Math.sin(pitch)+y*Math.cos(pitch),Math.hypot(x,z))/rad
 }else{
   const span=Math.tan(fov/2)
   const bx=Math.max(0,1-span*(Math.abs(Math.cos(roll))+H/W*Math.abs(Math.sin(roll))))
   const by=Math.max(0,1/aspect-span*(Math.abs(Math.sin(roll))+H/W*Math.abs(Math.cos(roll))))
   p[0]=clamp(yaw+x,-bx,bx)/rad;p[1]=clamp(pitch+y,-by,by)/rad
 }
 return p
}
function quality(gray,m,old){
 if(!m)return {score:0,confidence:0}
 let sharp=0,count=0
 for(let y=m.y-m.r+1;y<m.y+m.r;y++)for(let x=m.x-m.r+1;x<m.x+m.r;x++){
   const k=y*W+x
   sharp+=Math.abs(4*gray[k]-gray[k-1]-gray[k+1]-gray[k-W]-gray[k+W]);count++
 }
 const detail=Math.min(1,sharp/count/24)
 const framing=1-Math.min(1,Math.hypot(m.x-W/2,m.y-H/2)/(W/2))
 const motion=old?Math.min(1,Math.hypot(m.x-old.x,m.y-old.y)/23):0
 return {confidence:m.confidence,detail,framing,motion,
    score:.55*m.confidence+.2*detail+.15*framing+.1*(1-motion)}
}
// Require a sustained lead and two seconds between changes. Do not cut on a tie.
function recommend(rows,initial,existing=[]){
 const cuts=[]
 let current=initial,last=-Infinity,candidate=-1,streak=0
 let next=0
 for(const row of rows){
   while(next<existing.length&&existing[next].t<=row.t){
     const cut=existing[next++]
     current=cut.i;last=cut.t;streak=0
   }
   if(next<existing.length&&existing[next].t-row.t<2)continue
   const scores=row.angles.map(a=>a.score),i=scores.indexOf(Math.max(...scores))
   if(i===current||scores[i]<.56||scores[i]-scores[current]<.09){streak=0;continue}
   streak=i===candidate?streak+1:1;candidate=i
   if(streak<3||row.t-last<2||rows.at(-1).t-row.t<.5)continue
   const reason=!scores[current]?'subject lost':row.angles[i].detail>row.angles[current].detail?'more detail':'stronger framing or steadier view'
   cuts.push({t:row.t,i,reason,score:scores[i]});current=i;last=row.t;streak=0
 }
 return cuts
}
function readGray(i){
 const a=document.createElement('canvas');a.width=W;a.height=H
 const g=a.getContext('2d',{willReadFrequently:true})
 g.drawImage(cards[i].querySelector('canvas'),0,0,W,H)
 const data=g.getImageData(0,0,W,H).data,gray=new Uint8Array(W*H)
 for(let j=0;j<gray.length;j++)gray[j]=(data[4*j]+2*data[4*j+1]+data[4*j+2])/4
 return gray
}
function decodeAt(v,t){
 return new Promise((ok,no)=>{
   if(Math.abs(v.currentTime-t)<.0001&&!v.seeking&&v.readyState>=2)return ok()
   const done=()=>{clearTimeout(timer);v.removeEventListener('seeked',done);ok()}
   const timer=setTimeout(()=>{v.removeEventListener('seeked',done);no(Error('Video seek timed out'))},5000)
   v.addEventListener('seeked',done);v.currentTime=t
 })
}
let picking=false,anchors=[],analysis=null,busy=false,abort=false
function clearTrack(){
 picking=false;anchors=[];analysis=null
 document.querySelectorAll('.marker').forEach(m=>m.hidden=true)
 $('trackInfo').textContent='Select a textured feature on a camera view.'
 $('suggestions').replaceChildren()
 $('follow').disabled=$('takeCuts').disabled=$('analyze').disabled=true
 $('pick').classList.remove('on')
}
function selectPoint(i,e){
 if(!picking)return cut(i)
 const r=e.target.getBoundingClientRect()
 const x=clamp(Math.floor((e.clientX-r.left)*W/r.width),R,W-R-1)
 const y=clamp(Math.floor((e.clientY-r.top)*H/r.height),R,H-R-1)
 if(anchors.length&&anchors[0].t!==now){clearTrack();picking=true}
 pause()
 anchors=anchors.filter(a=>a.i!==i)
 anchors.push({i,x,y,r:R,t:now,confidence:1})
 $('trackInfo').textContent='Selected '+anchors.map(a=>'C'+(a.i+1)).join(', ')+'. Mark the same feature on other angles or start tracking.'
 $('analyze').disabled=false
 const marker=cards[i].querySelector('.marker')
 marker.style.left=(100*x/W)+'%';marker.style.top=(100*y/H)+'%';marker.hidden=false
}
function summary(){
 const {rows,cuts}=analysis
 const stats=vids.map((_,i)=>{
   const hits=rows.map(r=>r.angles[i]).filter(a=>a.confidence)
   return 'C'+(i+1)+' · '+hits.length+'/'+rows.length+(hits.length?' matched · '+Math.round(100*hits.reduce((s,a)=>s+a.confidence,0)/hits.length)+'% similarity':' · no match')
 })
 $('trackInfo').textContent=stats.join('   /   ')+(cuts.length?'':'   /   No sustained advantage for a cut.')
 $('suggestions').replaceChildren(...cuts.map(c=>button(c.t.toFixed(2)+' s → C'+(c.i+1)+' · '+c.reason,()=>seek(c.t))))
 $('follow').disabled=!vids.some((_,i)=>rows.filter(r=>r.angles[i].pose).length>=3)
 $('takeCuts').disabled=!cuts.length
}
// Overlapping rectilinear tiles include both poles and cross the yaw wrap.
function searchSphere(i,ref,base){
 const options=[]
 for(const pitch of [-60,0,60])for(const yaw of [-180,-90,0,90]){
   const tile=[yaw,pitch,0,110]
   draw[i](vids[i],tile,true)
   const gray=readGray(i),m=match(gray,ref,null)
   if(!m)continue
   const pose=recenter(tile,m,true,2)
   pose[2]=base[2];pose[3]=base[3]
   options.push({m,pose,gray})
 }
 options.sort((a,b)=>b.m.confidence-a.m.confidence)
 const top=options[0]
 if(!top)return null
 for(const other of options.slice(1)){
   const dyaw=(other.pose[0]-top.pose[0]+540)%360-180
   if(Math.hypot(dyaw*Math.cos(top.pose[1]*Math.PI/180),other.pose[1]-top.pose[1])>10&&
      top.m.confidence-other.m.confidence<.06)return null
 }
 return top
}
async function analyze(){
 if(!anchors.length||busy)return
 pause();analysis=null;busy=true;abort=false;picking=false
 $('pick').classList.remove('on')
 document.querySelectorAll('.marker').forEach(m=>m.hidden=true)
 const t0=anchors[0].t,bases=vids.map((_,i)=>at(i,t0)),rows=[]
 const tracks=vids.map((_,i)=>({point:anchors.find(a=>a.i===i)}))
 const limit=Math.min(end,t0+Number($('length').value))
 for(const el of document.querySelectorAll('main,header,footer,#trackControls'))el.inert=true
 $('suggestions').replaceChildren()
 $('cancelTrack').hidden=false
 try{
   for(let j=0;t0+j/5<=limit&&!abort;j++){
     const t=t0+j/5
     await Promise.all(vids.map((v,i)=>decodeAt(v,t*state.rates[i]+state.trims[i])))
     const gray=vids.map((v,i)=>{draw[i](v,bases[i],sources[i].pano);return readGray(i)})
     if(!j){
       for(const a of anchors){
         tracks[a.i].ref=patch(gray[a.i],a.x,a.y)
         if(!tracks[a.i].ref)throw Error('Choose a feature with more contrast on C'+(a.i+1))
       }
     }
     const angles=tracks.map((tr,i)=>{
       const old=tr.point
       if(!old&&j%5)return quality(null,null)
       const ref=tr.ref||tracks[anchors[0].i].ref
       const full=sources[i].pano&&$('sphere').checked
       let m=!j&&old?old:match(gray[i],ref,old)
       let found=null
       if(!m&&full&&j%5===0){
         found=searchSphere(i,ref,bases[i])
         if(found){m=found.m;gray[i]=found.gray}
       }
       tr.point=m
       const q=quality(gray[i],m,old)
       if(m){
         const fresh=patch(gray[i],m.x,m.y,m.r)
         if(!tr.ref)tr.ref=fresh
         if(old&&m.confidence>.9&&j){
           // Keep most of the original appearance to limit drift.
           if(!tr.seed)tr.seed=tr.ref
           tr.ref=fresh.map((v,k)=>.75*tr.seed[k]+.25*v)
         }
         q.pose=found?.pose||recenter(bases[i],m,sources[i].pano,vids[i].videoWidth/vids[i].videoHeight)
         if(full&&(found||Math.abs(m.x-W/2)>W*.26||Math.abs(m.y-H/2)>H*.26)){
           bases[i]=q.pose.slice()
           tr.point={x:W/2,y:H/2,r:R,confidence:m.confidence}
         }
       }
       return q
     })
     rows.push({t,angles})
     $('trackInfo').textContent='Tracking '+t.toFixed(1)+' / '+limit.toFixed(1)+' s'
     await new Promise(ok=>setTimeout(ok,0))
   }
   if(abort){clearTrack();return}
   analysis={rows,cuts:recommend(rows,0,state.cuts)}
   summary()
 }catch(e){clearTrack();$('trackInfo').textContent=e.message}
 finally{
   busy=false;$('cancelTrack').hidden=true
   for(const el of document.querySelectorAll('main,header,footer,#trackControls'))el.inert=false
   seek(t0)
 }
}
function applyTracking(){
 if(!analysis)return
 remember()
 state.keys.forEach((keys,i)=>{
   const additions=[]
   for(const row of analysis.rows){
     const point=row.angles[i].pose
     if(!point)continue
     const prev=additions.at(-1)
     if(prev&&row.t-prev.t<.35)continue
     additions.push({t:row.t,pose:point})
   }
   if(additions.length<2)return
   // Preserve manual keys and hold the previous view across gaps in detection.
   const extras=[]
   for(let j=1;j<additions.length;j++){
     const a=additions[j-1],b=additions[j]
     if(b.t-a.t>.61)extras.push({t:b.t-.1,pose:a.pose})
   }
   state.keys[i]=keys.concat([...additions,...extras].filter(a=>!keys.some(k=>Math.abs(k.t-a.t)<.001))).sort((a,b)=>a.t-b.t)
 })
 $('follow').disabled=true;paint()
}
function applyCuts(){
 if(!analysis?.cuts.length)return
 remember()
 for(const {t,i} of analysis.cuts){
   if(!state.cuts.some(c=>Math.abs(c.t-t)<.001))state.cuts.push({t,i})
 }
 state.cuts.sort((a,b)=>a.t-b.t)
 $('takeCuts').disabled=true;rail();paint()
}
$('pick').onclick=()=>{pause();clearTrack();picking=true;$('pick').classList.add('on');$('trackInfo').textContent='Click the subject on one or more camera thumbnails at this time.'}
$('analyze').onclick=analyze
$('cancelTrack').onclick=()=>abort=true
$('follow').onclick=applyTracking
$('takeCuts').onclick=applyCuts
