// Run with node tools/test_multicam_track.js. Only the numeric tracker runs.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const source = fs.readFileSync(__dirname+'/multicam-track.js','utf8')
new vm.Script(source)
const {patch,match,recenter,quality,recommend} = vm.runInNewContext(
  'const clamp=(x,a,b)=>Math.max(a,Math.min(b,x));\n'+source.split('function readGray')[0]+
  '\n;({patch,match,recenter,quality,recommend})')
function field(...centers) {
  const g = new Uint8Array(256*144)
  for(const cx of centers)for(let j=-9;j<=9;j++)for(let i=-9;i<=9;i++)
    g[(72+j)*256+cx+i]=128+65*Math.sin(i*.6+j*.25)+40*Math.cos(j*.8)
  return g
}
const ref=patch(field(120),120,72)
assert.equal(patch(field(),120,72),null)
assert.equal(match(field(),ref,null),null)
assert.equal(match(field(60,150),ref,null),null)
const m=match(field(150),ref,null)
assert.equal(m.x,150)
assert.equal(m.y,72)
const moved=match(field(154),ref,m)
assert.equal(moved.x,154)
assert.ok(quality(field(154),moved,m).score>0.7)
assert.ok(recenter([179,0,0,90],m,true,2)[0]<-160)
assert.ok(Math.abs(recenter([0,0,0,90],m,false,1)[0])<1e-8)
function suggest(scores) {
  return recommend(scores.map(([a,b],i)=>({t:i/5,angles:[{score:a},{score:b}]})),0)
}
assert.equal(suggest(Array(10).fill([0,0])).length,0)
assert.equal(suggest([[0,1],[0,1],...Array(6).fill([1,0])]).length,0)
const cuts=suggest([...Array(5).fill([0,.85]),...Array(15).fill([.95,.6])])
assert.equal(cuts.length,2)
assert.equal(cuts[0].reason,'subject lost')
assert.ok(cuts[1].t-cuts[0].t>=2)
const rows=Array.from({length:20},(_,i)=>({t:i/5,angles:[{score:0},{score:.9}]}))
assert.equal(recommend(rows,0,[{t:0,i:0},{t:2.5,i:1}]).length,0)
console.log('Tracking and cut checks passed')
