"""Instrument a private copy of the native export pipeline for 8K seam A/B tests."""
from pathlib import Path
import shutil
import subprocess
import os
import tempfile

root = Path(__file__).resolve().parents[1]


def replace(path,before,after):
    text = path.read_text()
    if text.count(before)!=1:
        raise ValueError(f'Check instrumentation against {path}')
    path.write_text(text.replace(before,after))


def build(lab):
    for name in ('Cargo.toml','Cargo.lock'):
        shutil.copy2(root/name,lab/name)
    shutil.copytree(root/'crates',lab/'crates')
    crates = lab/'crates'
    app = crates/'export/examples/multicam_view.rs'
    replace(app,'Out::Pano(1920)','Out::Pano(7680)')
    replace(app,'deep: w != 0','deep: true')
    replace(app,'16000000','240000000')
    replace(crates/'export/src/lib.rs','dr.pose(&c.pose(k));','''stitch::LAB_FRAME.store(k, std::sync::atomic::Ordering::Relaxed);
                            dr.pose(&c.pose(k));''')
    lib = crates/'stitch/src/lib.rs'
    replace(lib,'use calib::PLEN;', '''use calib::PLEN;
pub static LAB_FRAME: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);''')
    replace(lib,'struct State {','struct State {\n    trial: wgpu::Buffer,')
    replace(lib,'let pb = init(d, bytemuck::bytes_of(p), U::STORAGE);','''let mut data = p.to_vec();
        data.resize(PLEN+3601,0.0);
        let pb = init(d, bytemuck::cast_slice(&data), U::STORAGE | U::COPY_DST);''')
    replace(lib,'\n            pose,\n','\n            trial: pb,\n            pose,\n')
    replace(lib,'pub fn pose(&self, p: &Pose) {','''pub fn pose(&self, p: &Pose) {
        let k = LAB_FRAME.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("GYRO {k} {:?}", p.bytes());
        if let Some(dir) = std::env::var_os("SEAM_FIELDS") {
            let data = std::fs::read(std::path::PathBuf::from(dir).join(k.to_string())).unwrap();
            assert_eq!(data.len(),3601*4);
            self.cx.q.write_buffer(&self.st.trial,(PLEN*4) as u64,&data);
        }''')
    shader = crates/'stitch/src/stitch.wgsl'
    replace(shader,'''fn seam(w: vec3f, n: f32) -> vec3f {
    let a = look(0u, w);
    let b = look(1u, w);''','''fn seam(w: vec3f, n: f32) -> vec3f {
    let a = look(0u, w);
    var b = look(1u, w);
    if P[96] > 0.0 && abs(w.x) < 0.14 && b.z > 0.999 {
        let angle = fract(atan2(w.y,w.z)/(2.0*PI)+1.0)*3600.0;
        let j = u32(angle)%3600u;
        let delta = mix(P[97u+j],P[97u+(j+1u)%3600u],fract(angle));
        let crossAngle = asin(w.x);
        let theta = crossAngle+radians(delta*0.1)*clamp((8.0-abs(degrees(crossAngle)))/5.0,0.0,1.0);
        let shifted = look(1u,vec3f(sin(theta),normalize(w.yz)*cos(theta)));
        if shifted.z > 0.999 { b = shifted; }
    }''')
    isolated = root/'target/gyro-build'
    subprocess.run(['cargo','build','--locked','-p','export','--example','multicam_view'],
        cwd=lab,env=dict(os.environ,CARGO_TARGET_DIR=str(isolated)),check=True)
    exe = isolated/'debug/examples/multicam_view'
    shutil.copy2(exe,root/'target/gyro_trial')


if __name__=='__main__':
    (root/'target').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root/'target') as lab:
        build(Path(lab))
