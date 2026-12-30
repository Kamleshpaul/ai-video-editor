// The steps of a frame, one entry point each, twins of those in cpu.rs. Layers are in linear
// light and premultiplied. `u` holds the numbers of the step being drawn.
@group(0) @binding(0) var<uniform> u: array<vec4f, 16>;
@group(0) @binding(1) var a: texture_2d<f32>;
@group(0) @binding(2) var b: texture_2d<f32>;
@group(0) @binding(3) var linear_: sampler;

@vertex
fn everywhere(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i & 2u) * 2 - 1), 0.0, 1.0);
}

fn size_a() -> vec2f { return vec2f(textureDimensions(a)); }
fn at_a(p: vec2f) -> vec4f { return textureLoad(a, vec2i(p), 0); }
fn at_b(p: vec2f) -> vec4f { return textureLoad(b, vec2i(p), 0); }
fn sample_a(p: vec2f) -> vec4f { return textureSampleLevel(a, linear_, p / size_a(), 0.0); }
fn sample_b(p: vec2f) -> vec4f { return textureSampleLevel(b, linear_, p / vec2f(textureDimensions(b)), 0.0); }

// As sample_a, but clear outside, with soft edges.
fn inside(p: vec2f, size: vec2f) -> f32 {
    let k = clamp(min(p + 0.5, size - p + 0.5), vec2f(0.0), vec2f(1.0));
    return k.x * k.y;
}
fn clear_a(p: vec2f) -> vec4f { return sample_a(p) * inside(p, size_a()); }

fn back(m: vec4f, by: vec2f, p: vec2f) -> vec2f {
    return vec2f(m.x * p.x + m.z * p.y, m.y * p.x + m.w * p.y) + by;
}
fn over(top: vec4f, under: vec4f) -> vec4f { return top + under * (1.0 - top.a); }
fn screen(p: vec4f, q: vec4f) -> vec4f { return p + q - p * q; }

fn covers(rect: vec4f, p: vec2f, radius: f32, scale: f32) -> f32 {
    let middle = rect.zw * 0.5;
    let r = min(radius, min(middle.x, middle.y));
    let q = abs(p - rect.xy - middle) - middle + r;
    let away = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
    return clamp(0.5 - away * scale, 0.0, 1.0);
}

fn to_srgb(v: vec3f) -> vec3f {
    return select(1.055 * pow(max(v, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3f(0.0031308));
}
fn to_linear(v: f32) -> f32 {
    if (v <= 0.04045) { return v / 12.92; }
    return pow((v + 0.055) / 1.055, 2.4);
}

fn noise(p: vec2f, seed: u32) -> f32 {
    var v = (bitcast<u32>(i32(p.x)) * 0x85EBCA6Bu) ^ (bitcast<u32>(i32(p.y)) * 0xC2B2AE35u) ^ seed;
    v = (v ^ (v >> 15u)) * 0x2C1B3C6Du;
    v = (v ^ (v >> 12u)) * 0x297A2D39u;
    return f32((v ^ (v >> 15u)) >> 8u) / 16777216.0;
}

fn curve(i: i32) -> f32 { return u[9 + i / 4][i % 4]; }

// Twin of Grade::apply in grade.rs.
fn graded(was: vec4f, p: vec2f) -> vec4f {
    if (u[4].w == 0.0 || was.a <= 0.0) { return was; }
    let weights = vec3f(0.2126, 0.7152, 0.0722);
    var c = was.rgb / was.a * u[5].x;
    let l = dot(c, weights);
    c = ((l + (c - l) * u[5].y) - 0.5) * u[5].z + 0.5;
    c = max(c * u[6].xyz, vec3f(0.0));
    if (u[5].w != 0.0) {
        let most = clamp(max(c.r, max(c.g, c.b)), 1e-5, 1.0);
        let v = to_srgb(vec3f(most)).x;
        var tones = array<f32, 9>(0.0, 20.0, 50.0, 90.0, 128.0, 170.0, 210.0, 240.0, 255.0);
        var i = 0;
        for (var n = 1; n < 8; n++) { if (v * 255.0 >= tones[n]) { i = n; } }
        let t = (v * 255.0 - tones[i]) / (tones[i + 1] - tones[i]);
        c *= to_linear(clamp(v + mix(curve(i), curve(i + 1), t), 0.0, 1.0)) / most;
    }
    if (u[6].w > 0.0) {
        let q = (p - u[7].yz) * u[7].w;
        let d = dot(q, q);
        c *= exp(-u[6].w * d * (0.264 + 0.04 * d));
    }
    if (u[7].x > 0.0) {
        let n = noise(p, (u32(u[8].x) << 16u) | u32(u[8].y));
        let v = clamp(c, vec3f(0.0), vec3f(1.0));
        var soft = v + (2.0 * n - 1.0) * (sqrt(v) - v);
        if (n <= 0.5) { soft = v - (1.0 - 2.0 * n) * v * (1.0 - v); }
        c = v + (soft - v) * u[7].x;
    }
    return vec4f(c * was.a, was.a);
}

@fragment
fn filled(@builtin(position) at: vec4f) -> @location(0) vec4f { return u[0]; }

@fragment
fn close_up(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return sample_a(size_a() * 0.5 + (at.xy - u[0].xy) * u[0].z);
}

@fragment
fn shot(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = back(u[0], u[1].xy, at.xy);
    let cover = covers(u[3], p, u[4].x, u[4].y) * u[1].w;
    if (cover <= 0.0) { return vec4f(0.0); }
    var c = sample_a((p - u[2].xy) * u[1].z);
    if (u[4].z != 0.0) { c = over(c * covers(u[2], p, 0.0, u[4].y), sample_b(p * 0.25)); }
    return graded(c, p) * cover;
}

@fragment
fn laid(@builtin(position) at: vec4f) -> @location(0) vec4f { return over(at_b(at.xy) * u[0].x, at_a(at.xy)); }

@fragment
fn words(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let under = at_a(at.xy);
    let p = back(u[0], u[1].xy, at.xy);
    return over(sample_b(p) * inside(p, vec2f(textureDimensions(b))) * u[1].z, under);
}

@fragment
fn moved(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = back(u[0], u[1].xy, at.xy);
    if (u[1].z != 0.0) { return clear_a(p); }
    return sample_a(p);
}

@fragment
fn shrunk(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let n = i32(u[0].x);
    let last = vec2i(textureDimensions(a)) - 1;
    let was = vec2i(at.xy) * n;
    var sum = vec4f(0.0);
    for (var y = 0; y < n; y++) {
        for (var x = 0; x < n; x++) { sum += textureLoad(a, min(was + vec2i(x, y), last), 0); }
    }
    return sum / f32(n * n);
}

@fragment
fn blurred(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let last = vec2i(textureDimensions(a)) - 1;
    let reach = i32(ceil(u[0].z * 3.0));
    var sum = vec4f(0.0);
    var all = 0.0;
    for (var i = -reach; i <= reach; i++) {
        let k = exp(-f32(i * i) / (2.0 * u[0].z * u[0].z));
        sum += textureLoad(a, clamp(vec2i(at.xy) + vec2i(u[0].xy) * i, vec2i(0), last), 0) * k;
        all += k;
    }
    return sum / all;
}

@fragment
fn smeared(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let last = i32(textureDimensions(a).x) - 1;
    let reach = i32(u[0].x);
    var sum = vec4f(0.0);
    for (var i = -reach; i <= reach; i++) {
        sum += textureLoad(a, vec2i(clamp(i32(at.x) + i, 0, last), i32(at.y)), 0);
    }
    return sum / f32(2 * reach + 1);
}

@fragment
fn multiplied(@builtin(position) at: vec4f) -> @location(0) vec4f { return at_a(at.xy) * u[0]; }

@fragment
fn apart(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let by = vec2f(u[0].x, 0.0);
    let r = clear_a(at.xy + by);
    let g = at_a(at.xy);
    let l = clear_a(at.xy - by);
    return vec4f(r.r, g.g, l.b, max(r.a, max(g.a, l.a)));
}

@fragment
fn mirrored(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let w = i32(textureDimensions(a).x);
    var x = i32(at.x);
    if (x >= (w + 1) / 2) { x = w - 1 - x; }
    return textureLoad(a, vec2i(x, i32(at.y)), 0);
}

@fragment
fn blocks(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let side = u[0].x;
    let h = size_a().y;
    let p = (floor(vec2f(at.x, h - at.y) / side) + 0.5) * side;
    return sample_a(vec2f(p.x, h - p.y));
}

@fragment
fn lit(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return screen(clamp(at_a(at.xy), vec4f(0.0), vec4f(1.0)), at_b(at.xy) * u[0].x);
}

@fragment
fn leak(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = at_a(at.xy);
    let k = clamp(1.0 - length(at.xy - u[0].xy) / u[0].z, 0.0, 1.0);
    return vec4f(screen(clamp(p, vec4f(0.0), vec4f(1.0)), u[1] * k * p.a).rgb, p.a);
}

@fragment
fn circle(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let k = clamp(1.0 - (length(at.xy - size_a() * 0.5) - u[0].x) / 2.0, 0.0, 1.0);
    return mix(at_a(at.xy), at_b(at.xy), k);
}

@fragment
fn finished(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(to_srgb(clamp(at_a(at.xy).rgb, vec3f(0.0), vec3f(1.0))), 1.0);
}
