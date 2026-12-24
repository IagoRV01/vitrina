// Vitrina: one instanced SDF pipeline for every 2D primitive (physical pixels).
struct Globals {
    size: vec2<f32>,
    // top-left corner of the canvas inside the surface it is a part of
    origin: vec2<f32>,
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
    @location(9) @interpolate(flat) uv: vec4<f32>,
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
    let q = (p - G.origin) / G.size * 2.0;
    o.pos = vec4<f32>(q.x - 1.0, 1.0 - q.y, 0.0, 1.0);
    o.px = p;
    o.tuv = mix(v.uv.xy, v.uv.zw, c);
    o.rect = v.rect;
    o.col0 = v.col0;
    o.col1 = v.col1;
    o.clip = v.clip;
    o.p0 = v.p0;
    o.p1 = v.p1;
    o.p2 = v.p2;
    o.uv = v.uv;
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

// ---- Liquid Glass -------------------------------------------------------------------
// Continuous ("squircle") corners: the corner arc uses a p-norm a little above 2.
const SQ: f32 = 2.45;

fn sd_squircle(p: vec2<f32>, center: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - center) - half + vec2<f32>(r, r);
    let m = max(q, vec2<f32>(0.0, 0.0)) / r;
    let l = pow(pow(m.x, SQ) + pow(m.y, SQ), 1.0 / SQ) * r;
    return l + min(max(q.x, q.y), 0.0) - r;
}

/// Backdrop around pixel `p`, blurred over `rad` pixels (Vogel disk on a mip level).
fn backdrop(p: vec2<f32>, m: vec4<f32>, rad: f32) -> vec3<f32> {
    let dim = vec2<f32>(textureDimensions(img_t, 0));
    let texel = m.x * dim.x; // texels per pixel
    let lod = max(log2(max(rad * texel * 0.55, 1.0)), 0.0);
    var acc = vec3<f32>(0.0, 0.0, 0.0);
    var sum = 0.0;
    for (var k = 0; k < 28; k = k + 1) {
        let f = (f32(k) + 0.5) / 28.0;
        let r = sqrt(f);
        let th = f32(k) * 2.399963;
        let w = exp(-2.0 * f);
        let q = p + vec2<f32>(cos(th), sin(th)) * r * rad;
        acc = acc + textureSampleLevel(img_t, samp, q * m.xy + m.zw, lod).rgb * w;
        sum = sum + w;
    }
    return acc / sum;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

/// p0 = corner radius, bezel width, glass thickness, blur (px); p1 = saturation,
/// 1 when there is a backdrop picture, darkness 0..1, pixels per point; col0 = tint;
/// uv = pixel -> backdrop texture (scale, offset). Returns premultiplied colour.
fn glass(i: VOut) -> vec4<f32> {
    let half = i.rect.zw * 0.5;
    let ctr = i.rect.xy + half;
    let r = min(i.p0.x, min(half.x, half.y));
    let p = i.px;
    let d = sd_squircle(p, ctr, half, r);
    let a = cov(d);
    let s = i.p1.w;
    let t = max(-d, 0.0);
    let e = 0.75;
    let g = vec2<f32>(
        sd_squircle(p + vec2<f32>(e, 0.0), ctr, half, r) - sd_squircle(p - vec2<f32>(e, 0.0), ctr, half, r),
        sd_squircle(p + vec2<f32>(0.0, e), ctr, half, r) - sd_squircle(p - vec2<f32>(0.0, e), ctr, half, r));
    let n2 = g / max(length(g), 0.0001);

    // convex bezel: height and slope of y = (1 - (1-x)^4)^(1/4)
    let x = clamp(t / i.p0.y, 0.0, 1.0);
    let u = 1.0 - x;
    let k = max(1.0 - u * u * u * u, 0.0005);
    let h = pow(k, 0.25);
    let slope = min(u * u * u / pow(k, 0.75), 12.0);
    let n = normalize(vec3<f32>(n2 * slope, 1.0));
    let rf = refract(vec3<f32>(0.0, 0.0, -1.0), n, 1.0 / 1.5);
    let disp = rf.xy / max(-rf.z, 0.05) * (h * i.p0.y + i.p0.z);

    // light comes from the top left; the far edge catches a weaker second reflection
    let l = dot(n2, normalize(vec2<f32>(-0.62, -0.78)));
    let near = sqrt(max(l, 0.0));
    let far = sqrt(max(-l, 0.0));
    let line = 1.0 - smoothstep(0.0, 1.05 * s, abs(t - 0.45 * s));
    let rim = line * (0.12 + 0.20 * near + 0.12 * far);
    let glow = exp(-t / (2.4 * s)) * (0.05 + 0.03 * near + 0.09 * far);
    let light = rim + glow;

    if (i.p1.y < 0.5) {
        // no picture of what is behind (the compositor blurs it): tint plus light
        let ta = i.col0.a;
        let oa = clamp(ta + light * (1.0 - ta), 0.0, 1.0);
        return vec4<f32>(min(i.col0.rgb * ta + vec3<f32>(light), vec3<f32>(oa)), oa) * a;
    }

    // bending grows with the wavelength's index: red a little less, blue a little more
    let blur = mix(i.p0.w * 0.22, i.p0.w, smoothstep(0.0, 1.0, x));
    var c: vec3<f32>;
    if (x < 1.0) {
        c = vec3<f32>(
            backdrop(p + disp * 0.955, i.uv, blur).r,
            backdrop(p + disp, i.uv, blur).g,
            backdrop(p + disp * 1.045, i.uv, blur).b);
    } else {
        c = backdrop(p, i.uv, blur);
    }
    // vibrancy, then a tone curve that keeps white content readable on any wallpaper
    // (brightness is compressed on its own, so pale wallpapers keep their colour)
    let y = luma(c);
    // plus a little of the colour of the wider surroundings, as light scattered in the slab
    let far_c = backdrop(p, i.uv, 80.0 * s);
    let chroma = (c - vec3<f32>(y)) * i.p1.x + (far_c - vec3<f32>(luma(far_c))) * 0.4;
    let lift = 0.05 * (1.0 - smoothstep(0.0, 0.5, y));
    var yy = lift + min(y, 0.52) + max(y - 0.52, 0.0) * 0.44;
    yy = yy * mix(1.0, 0.62, i.p1.z);
    c = clamp(vec3<f32>(yy) + chroma * mix(1.0, 0.85, i.p1.z), vec3<f32>(0.0), vec3<f32>(1.0));
    c = mix(c, i.col0.rgb, i.col0.a);
    // the rim takes the colour of what it bends: part scale, part added light
    c = c * (1.0 + light * 0.9) + vec3<f32>(light * 0.82);
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0) * a;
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
    } else if (kind == 7) {
        var g = glass(i);
        if (i.clip.z > 0.0) {
            let h = i.clip.zw * 0.5;
            g = g * cov(sd_rrect(p, i.clip.xy + h, h, min(i.p2.y, min(h.x, h.y))));
        }
        return g;
    }
    if (i.clip.z > 0.0) {
        let h = i.clip.zw * 0.5;
        a = a * cov(sd_rrect(p, i.clip.xy + h, h, min(i.p2.y, min(h.x, h.y))));
    }
    let fa = col.a * a;
    return vec4<f32>(col.rgb * fa, fa);
}
