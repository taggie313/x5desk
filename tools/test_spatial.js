// Run with node tools/test_spatial.js [output-directory] [Director-path.json]
const fs=require('node:fs'),assert=require('node:assert/strict'),vm=require('node:vm')
const html=fs.readFileSync(__dirname+'/spatial.html','utf8')
const api=vm.runInNewContext(html.split('<script>')[1].split('\nstart()')[0]+
  '\n;({pcm,matrix,mix,view,validate,wave,reference,tour})',{Blob})
const {matrix,mix,view,validate,wave,reference,tour}=api
const eq=(u,v)=>assert(Math.abs(u-v)<1e-6)
const level=(pose,k)=>matrix(pose).map(row=>row[0]+row[k])
const front=level([0,0,0],3)
eq(front[0],front[1])
assert(level([90,0,0],3)[0]>level([90,0,0],3)[1])
assert(level([-90,0,0],3)[0]<level([-90,0,0],3)[1])
assert(level([0,0,90],2)[1]>level([0,0,90],2)[0])
eq(level([0,90,0],2)[0],front[0])
assert(level([0,0,0],1)[0]>level([0,0,0],1)[1])
eq(Math.abs(view({keys:[{t:0,yaw:179,pitch:0,roll:0},{t:1,yaw:-179,pitch:0,roll:0}]},.5)[0]),180)
assert.throws(()=>validate({version:1,ease:false,keys:[tour.keys[0],tour.keys[0]]}))
const f=reference(),a=mix(f,tour,false),b=mix(f,tour,true)
assert(a.every(n=>Number.isFinite(n)&&Math.abs(n)<1))
assert(a.some((n,i)=>i%2===0&&Math.abs(n-a[i+1])>.05))
assert(b.every((n,i)=>n===f[4*Math.floor(i/2)]*.5))
async function save(name,buffer,n){
  const bytes=Buffer.from(await wave(buffer,n).arrayBuffer())
  assert.equal(bytes.length,44+2*buffer.length)
  assert.equal(bytes.readUInt16LE(22),n)
  if(process.argv[2])fs.writeFileSync(process.argv[2]+'/'+name+'.wav',bytes)
}
async function run(){
  const raw=await wave(f,4).arrayBuffer()
  const decoded=api.pcm(raw)
  assert.equal(decoded.length,f.length)
  assert(decoded.every((v,i)=>Math.abs(v-f[i])<.00005))
  assert.throws(()=>api.pcm(raw.slice(0,200)))
  const stereo=await wave(a,2).arrayBuffer()
  assert.throws(()=>api.pcm(stereo))
  await save('reference',f,4)
  await save('orbit',a,2)
  await save('omni',b,2)
  if(process.argv[3]){
    const path=validate(JSON.parse(fs.readFileSync(process.argv[3])))
    assert(mix(f,path,false).every(Number.isFinite))
  }
  console.log('Spatial checks passed')
}
run().catch(e=>{console.error(e);process.exitCode=1})
