"""Isolated X6 Premium 8K trial. Only the copy under target is instrumented."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from build_gyro_trial import replace, root


def build(lab):
    for name in ('Cargo.toml', 'Cargo.lock'):
        shutil.copy2(root/name, lab/name)
    crates = lab/'crates'
    shutil.copytree(root/'crates', crates)
    app = crates/'export/examples/multicam_view.rs'
    replace(app, 'Out::Pano(1920)', 'Out::Pano(7680)')
    replace(app, 'deep: w != 0', 'deep: true')
    replace(app, '16000000', '240000000')
    replace(crates/'export/src/lib.rs', 'dr.pose(&c.pose(k));',
            'eprintln!("GYRO {k} {:?}", c.pose(k).bytes()); dr.pose(&c.pose(k));')
    lib = crates/'stitch/src/lib.rs'
    replace(lib, "fn bytes(&self) -> [f32; 20]", "pub fn bytes(&self) -> [f32; 20]")
    replace(lib, 'p: &[f32; PLEN]', 'p: &[f32]')
    replace(lib, 'bytemuck::bytes_of(p), U::STORAGE', 'bytemuck::cast_slice(p), U::STORAGE')
    replace(lib, 'let st = State::new(cx, &p, o.colour);', '''
        assert_eq!(PLEN, 96);
        assert_eq!((cal.version, cal.lens_type, cal.fov), (6, 193, 192.));
        let mut raw = cal.clone();
        raw.fov = 200.;
        for lens in &mut raw.lens {
            let Model::Omni { fx, fy, d, .. } = &mut lens.model else { panic!() };
            *fx /= 1.018;
            *fy /= 1.018;
            d[0] -= 0.056;
        }
        let mut params = p.to_vec();
        params.extend(raw.pack(fr, o.blend.clamp(0.,16.), o.flow.as_ref()));
        params.push(if std::env::var_os("NADIR_TRIAL").is_some() { 1. } else { 0. });
        let st = State::new(cx, &params, o.colour);''')
    shader = crates/'stitch/src/stitch.wgsl'
    replace(shader, 'fn look(k: u32, w: vec3f) -> vec3f {', '''
fn nadir_project(b: u32, ray: vec3f, body: vec3f) -> vec3f {
    let fit = project(b, ray);
    if P[192] == 0.0 || body.z >= -0.9063078 { return fit; }
    let raw = project(b + 96u, ray);
    let t = smoothstep(10.0, 25.0, degrees(acos(clamp(-body.z, -1.0, 1.0))));
    // Never interpolate an invalid lens coordinate toward the origin.
    if fit.z == 0.0 { return vec3f(raw.xy, raw.z * (1.0-t)); }
    if raw.z == 0.0 { return vec3f(fit.xy, fit.z * t); }
    return mix(raw, fit, t);
}
fn look(k: u32, w: vec3f) -> vec3f {''')
    replace(shader, 'let q = project(b, m * w);', 'let q = nadir_project(b, m * w, w);')
    replace(shader, 'return project(b, m * rot(-(q.y / h - 0.5) * rs.xyz, w));',
            'return nadir_project(b, m * rot(-(q.y / h - 0.5) * rs.xyz, w), w);')
    target = root/'target/gyro-build'
    subprocess.run(['cargo', 'build', '--locked', '-p', 'export', '--example', 'multicam_view'],
                   cwd=lab, env=dict(os.environ, CARGO_TARGET_DIR=str(target)), check=True)
    shutil.copy2(target/'debug/examples/multicam_view', root/'target/nadir_trial')


if __name__ == '__main__':
    (root/'target').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root/'target') as lab:
        build(Path(lab))
