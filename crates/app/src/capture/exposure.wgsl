// Measure the rendered, display-referred RGB picture, excluding webcam letterboxing.
struct Settings {
    viewport: vec4f,
    threshold: f32,
    stripe: f32,
    shadows: f32,
    waveform: f32,
    false_color: f32,
    edge_threshold: f32,
}
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> settings: Settings;
@group(0) @binding(2) var<storage,read_write> bins: array<atomic<u32>>;
@group(0) @binding(3) var overlay: texture_storage_2d<rgba8unorm, write>;

fn luma(rgb: vec3f) -> f32 {
    return dot(rgb, vec3f(0.2126,0.7152,0.0722));
}

// Fixed work even at 4K. The grid samples pixel centres across the visible view.
@compute @workgroup_size(8,8)
fn histogram(@builtin(global_invocation_id) id: vec3u) {
    let uv = (vec2f(id.xy)+0.5)/vec2f(256,144);
    let v = settings.viewport;
    let p = min(vec2u(v.xy+uv*v.zw),textureDimensions(picture)-1u);
    let y = luma(textureLoad(picture,p,0).rgb);
    let level = min(255u,u32(round(y*255.0)));
    // One 128 x 64 scope. Each column represents two horizontal samples.
    let wave = (63u - level/4u)*128u + id.x/2u;
    atomicAdd(&bins[select(level,wave,settings.waveform > 0.0)],1u);
}

@compute @workgroup_size(8,8)
fn zebra(@builtin(global_invocation_id) id: vec3u) {
    let p = id.xy;
    if any(p >= textureDimensions(picture)) { return; }
    let v = settings.viewport;
    let at = vec2f(p)+0.5;
    var color = textureLoad(picture,p,0);
    if all(at >= v.xy) && all(at < v.xy+v.zw) {
        let y = luma(color.rgb);
        let band = u32((at.x+at.y)/settings.stripe)%2u == 0u;
        if settings.false_color > 0.0 {
            color = vec4f(y,y,y,1.0);
            if y <= 0.05 { color = vec4f(0.1,0.25,1.0,1.0); }
            else if y >= 0.95 { color = vec4f(1.0,0.1,0.04,1.0); }
            else if y >= 0.90 { color = vec4f(1.0,0.85,0.0,1.0); }
            else if y >= 0.40 && y <= 0.50 { color = vec4f(0.0,1.0,0.35,1.0); }
        } else if settings.edge_threshold > 0.0 {
            // Skip the viewport boundary so letterboxing cannot create edges.
            if all(at >= v.xy+1.0) && all(at < v.xy+v.zw-1.0) {
                let dx = luma(textureLoad(picture,p+vec2u(1,0),0).rgb) - luma(textureLoad(picture,p-vec2u(1,0),0).rgb);
                let dy = luma(textureLoad(picture,p+vec2u(0,1),0).rgb) - luma(textureLoad(picture,p-vec2u(0,1),0).rgb);
                if length(vec2f(dx,dy)) >= settings.edge_threshold {
                    color = vec4f(0.0,1.0,1.0,1.0);
                }
            }
        } else if band && y >= settings.threshold {
            color = vec4f(0.78,0.16,0.06,1.0);
        } else if band && settings.shadows > 0.0 && y <= 0.05 {
            color = vec4f(0.16,0.62,1.0,1.0);
        }
    }
    textureStore(overlay,p,color);
}
