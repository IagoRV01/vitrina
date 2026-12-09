// Vitrina: one instanced SDF pipeline for every 2D primitive (physical pixels).
struct Globals {
    size: vec2<f32>,
    pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var atlas_t: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(1) @binding(0) var img_t: texture_2d<f32>;

struct VIn {
    @builtin(vertex_index) vi: u32,
    @location(0) rect: vec4<f32>,
    @location(1) col0: vec4<f32>,
    @location(2) col1: vec4<f32>,
    @location(3) uv: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) p0: vec4<f32>,
    @location(6) p1: vec4<f32>,
    @location(7) p2: vec4<f32>,
};

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) tuv: vec2<f32>,
    @location(2) @interpolate(flat) rect: vec4<f32>,
    @location(3) @interpolate(flat) col0: vec4<f32>,
    @location(4) @interpolate(flat) col1: vec4<f32>,
    @location(5) @interpolate(flat) clip: vec4<f32>,
    @location(6) @interpolate(flat) p0: vec4<f32>,
    @location(7) @interpolate(flat) p1: vec4<f32>,
    @location(8) @interpolate(flat) p2: vec4<f32>,
};

@vertex
fn vs(v: VIn) -> VOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0)
    );
    let c = corners[v.vi];
    let kind = i32(v.p2.x + 0.5);
    var m = 0.0;
    if (kind == 0) {
        m = v.p0.y + 1.0;
    }
    let lo = v.rect.xy - vec2<f32>(m, m);
    let hi = v.rect.xy + v.rect.zw + vec2<f32>(m, m);
    let p = mix(lo, hi, c);
    var o: VOut;
    o.pos = vec4<f32>(p.x / G.size.x * 2.0 - 1.0, 1.0 - p.y / G.size.y * 2.0, 0.0, 1.0);
    o.px = p;
    o.tuv = mix(v.uv.xy, v.uv.zw, c);
    o.rect = v.rect;
    o.col0 = v.col0;
    o.col1 = v.col1;
    o.clip = v.clip;
    o.p0 = v.p0;
    o.p1 = v.p1;
    o.p2 = v.p2;
    return o;
}

fn sd_rrect(p: vec2<f32>, center: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - center) - half + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.000001), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_tri(p: vec2<f32>, p0: vec2<f32>, p1: vec2<f32>, p2: vec2<f32>) -> f32 {
    let e0 = p1 - p0;
    let e1 = p2 - p1;
    let e2 = p0 - p2;
    let v0 = p - p0;
    let v1 = p - p1;
    let v2 = p - p2;
    let pq0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let pq1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let pq2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d = min(min(vec2<f32>(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x)),
                    vec2<f32>(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x))),
                vec2<f32>(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x)));
    return -sqrt(d.x) * sign(d.y);
}

fn cov(d: f32) -> f32 {
    return clamp(0.5 - d, 0.0, 1.0);
}

const TAU: f32 = 6.28318530718;

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    let kind = i32(i.p2.x + 0.5);
    let p = i.px;
    var col = i.col0;
    var a = 1.0;
    if (kind == 0) {
        let half = i.rect.zw * 0.5;
        let ctr = i.rect.xy + half;
        let r = min(i.p0.x, min(half.x, half.y));
        let d = sd_rrect(p, ctr, half, r);
        if (i.p0.z > 0.0) {
            a = cov(abs(d + i.p0.z * 0.5) - i.p0.z * 0.5);
        } else if (i.p0.y > 0.0) {
            a = 1.0 - smoothstep(-i.p0.y, i.p0.y, d);
        } else {
            a = cov(d);
        }
        let gm = i32(i.p2.z + 0.5);
        if (gm == 1) {
            col = mix(i.col0, i.col1, clamp((p.y - i.rect.y) / max(i.rect.w, 1.0), 0.0, 1.0));
        } else if (gm == 2) {
            col = mix(i.col0, i.col1, clamp((p.x - i.rect.x) / max(i.rect.z, 1.0), 0.0, 1.0));
        }
    } else if (kind == 1) {
        let c = i.p0.xy;
        let R = i.p0.z;
        let t = i.p0.w;
        let st = i.p1.x;
        let sw = i.p1.y;
        let q = p - c;
        var ang = atan2(q.x, -q.y);
        if (ang < 0.0) { ang = ang + TAU; }
        var rel = ang - st;
        rel = rel - floor(rel / TAU) * TAU;
        var d = 0.0;
        if (sw >= TAU - 0.0001 || rel <= sw) {
            d = abs(length(q) - R) - t * 0.5;
        } else {
            let e0 = c + R * vec2<f32>(sin(st), -cos(st));
            let e1 = c + R * vec2<f32>(sin(st + sw), -cos(st + sw));
            d = min(length(p - e0), length(p - e1)) - t * 0.5;
        }
        a = cov(d);
    } else if (kind == 2) {
        a = cov(sd_seg(p, i.p0.xy, i.p0.zw) - i.p1.x * 0.5);
    } else if (kind == 3) {
        a = cov(sd_tri(p, i.p0.xy, i.p0.zw, i.p1.xy) - i.p1.z);
    } else if (kind == 4) {
        let cv = textureSampleLevel(atlas_t, samp, i.tuv, 0.0).r;
        // slight gamma boost so light text on dark backgrounds is not too thin
        a = pow(cv, 0.85);
    } else if (kind == 5) {
        let half = i.rect.zw * 0.5;
        let ctr = i.rect.xy + half;
        let t = textureSampleLevel(img_t, samp, i.tuv, 0.0);
        col = vec4<f32>(t.rgb, t.a * i.col0.a);
        a = cov(sd_rrect(p, ctr, half, min(i.p0.x, min(half.x, half.y))));
    } else if (kind == 6) {
        let d1 = length(p - i.p0.xy) - i.p0.z;
        let d2 = length(p - (i.p0.xy + i.p1.xy)) - i.p0.w;
        a = cov(max(d1, -d2));
    }
    if (i.clip.z > 0.0) {
        let h = i.clip.zw * 0.5;
        a = a * cov(sd_rrect(p, i.clip.xy + h, h, min(i.p2.y, min(h.x, h.y))));
    }
    let fa = col.a * a;
    return vec4<f32>(col.rgb * fa, fa);
}
