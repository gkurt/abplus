struct Frame {
    view: mat4x4<f32>,
    // Where the viewer is.
    eye: vec4<f32>,
    // How wide a point is on each axis, in the space of the screen.
    dot: vec4<f32>,
}

struct Place {
    at: mat4x4<f32>,
    normals: mat4x4<f32>,
    tint: vec4<f32>,
    // Whether faces have directions of their own, whether it is a mirror image, and whether corners have colours.
    how: vec4<f32>,
}

struct Material {
    base: vec4<f32>,
    // The fourth is 1 for what needs no light.
    glow: vec4<f32>,
    // Metal, roughness, how strong bumps are, and what is cut off.
    look: vec4<f32>,
    // How alpha is used: 0 for nothing, 1 to cut and 2 to blend. Then which pictures there are.
    alpha: vec4<f32>,
    has: vec4<f32>,
    turned: array<vec4<f32>, 5>,
    start: array<vec4<f32>, 5>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> place: Place;
@group(2) @binding(0) var<uniform> material: Material;
@group(2) @binding(1) var base_picture: texture_2d<f32>;
@group(2) @binding(2) var rough_picture: texture_2d<f32>;
@group(2) @binding(3) var normal_picture: texture_2d<f32>;
@group(2) @binding(4) var shade_picture: texture_2d<f32>;
@group(2) @binding(5) var glow_picture: texture_2d<f32>;
@group(2) @binding(6) var smooth_sampler: sampler;

struct Corner {
    @location(0) at: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) uv: vec2<f32>,
}

struct Out {
    @builtin(position) screen: vec4<f32>,
    // From the viewer, so that small numbers stay exact.
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) uv: vec2<f32>,
}

fn light_of(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn colour_of(c: vec3<f32>) -> vec3<f32> {
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3<f32>(0.0031308));
}

fn placed(in: Corner) -> Out {
    var out: Out;
    let at = place.at * vec4<f32>(in.at, 1.0);
    out.screen = frame.view * at;
    out.at = at.xyz - frame.eye.xyz;
    out.normal = (place.normals * vec4<f32>(in.normal.xyz, 0.0)).xyz;
    out.colour = in.colour;
    out.uv = in.uv;
    return out;
}

@vertex
fn corner(in: Corner) -> Out {
    return placed(in);
}

// A line on a face, a little in front of it.
@vertex
fn edge(in: Corner) -> Out {
    var out = placed(in);
    out.screen = frame.view * vec4<f32>(frame.eye.xyz + out.at * 0.9985, 1.0);
    return out;
}

// Four corners around a point.
@vertex
fn point(in: Corner, @builtin(vertex_index) i: u32) -> Out {
    var out = placed(in);
    out.uv = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    out.screen.x += out.uv.x * frame.dot.x * out.screen.w;
    out.screen.y += out.uv.y * frame.dot.y * out.screen.w;
    return out;
}

// What a shape mirrors of the room around it: brighter above, with two lamps. How the room lights it from all sides together is a
// number for each direction in `face`, which is measured on what SceneKit makes of the same room.
fn room(d: vec3<f32>, rough: f32) -> vec3<f32> {
    let up = asin(clamp(d.y, -1.0, 1.0)) / 3.14159265 + 0.5;
    let soft = 0.02 + rough * 0.45;
    let low = mix(0.064, 0.214, smoothstep(0.0, 0.5, up));
    let high = mix(0.477, 0.888, smoothstep(0.52, 1.0, up));
    var light = mix(low, high, smoothstep(0.515 - soft, 0.515 + soft, up));
    let around = atan2(d.x, -d.z) / 6.2831853 + 0.5;
    let a = abs(vec2<f32>(around, up) - vec2<f32>(0.207, 0.734)) - vec2<f32>(0.09, 0.094);
    let b = abs(vec2<f32>(around, up) - vec2<f32>(0.742, 0.664)) - vec2<f32>(0.117, 0.07);
    let lamps = (1.0 - smoothstep(-soft * 0.2, soft * 0.2, max(a.x, a.y))) + (1.0 - smoothstep(-soft * 0.2, soft * 0.2, max(b.x, b.y)));
    light = mix(light, 1.0, clamp(lamps, 0.0, 1.0) * (1.0 - rough));
    return vec3<f32>(light * 1.6);
}

fn turned(which: u32, v: vec2<f32>) -> vec2<f32> {
    let t = material.turned[which];
    return vec2<f32>(t.x * v.x + t.z * v.y, t.y * v.x + t.w * v.y);
}

// What is in a picture at a place. Some drivers find nothing where the place is the same all over a face, so it always changes a little.
fn seen(picture: texture_2d<f32>, which: u32, uv: vec2<f32>, across: vec2<f32>, down: vec2<f32>) -> vec4<f32> {
    let a = turned(which, across) + vec2<f32>(1e-6, 0.0);
    let d = turned(which, down) + vec2<f32>(0.0, 1e-6);
    return textureSampleGrad(picture, smooth_sampler, turned(which, uv) + material.start[which].xy, a, d);
}

@fragment
fn face(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let across = dpdx(in.at);
    let down = dpdy(in.at);
    let across_uv = dpdx(in.uv);
    let down_uv = dpdy(in.uv);
    let to_eye = normalize(-in.at);
    var normal = in.normal;
    // The product of two steps across a small triangle can be too small for a number.
    if (place.how.x > 0.5) {
        normal = cross(normalize(across), normalize(down));
        if (dot(normal, to_eye) < 0.0) {
            normal = -normal;
        }
    } else if (front == (place.how.y > 0.5)) {
        normal = -normal;
    }
    normal = normalize(normal);

    let base_seen = seen(base_picture, 0u, in.uv, across_uv, down_uv);
    let rough_seen = seen(rough_picture, 1u, in.uv, across_uv, down_uv);
    let normal_seen = seen(normal_picture, 2u, in.uv, across_uv, down_uv).xyz;
    let shade_seen = seen(shade_picture, 3u, in.uv, across_uv, down_uv).x;
    let glow_seen = seen(glow_picture, 4u, in.uv, across_uv, down_uv).xyz;

    var base = material.base * base_seen;
    if (place.how.z > 0.5) {
        base *= vec4<f32>(light_of(in.colour.xyz), in.colour.w);
    }
    var alpha = 1.0;
    if (material.alpha.x > 1.5) {
        alpha = clamp(base.w, 0.0, 1.0);
    } else if (material.alpha.x > 0.5 && base.w < material.look.w) {
        discard;
    }
    let glow = material.glow.xyz * glow_seen;
    if (material.glow.w > 0.5) {
        return vec4<f32>(colour_of(base.xyz + glow) * alpha, alpha);
    }

    if (material.has.x > 0.5) {
        // Which way the picture goes on the face, from how its places change on the screen.
        let p = cross(down, normal);
        let q = cross(normal, across);
        let t = p * across_uv.x + q * down_uv.x;
        let b = p * across_uv.y + q * down_uv.y;
        let most = max(dot(t, t), dot(b, b));
        if (most > 0.0) {
            let by = 1.0 / sqrt(most);
            let bump = (normal_seen * 2.0 - 1.0) * vec3<f32>(material.look.z, -material.look.z, 1.0);
            normal = normalize(t * by * bump.x + b * by * bump.y + normal * bump.z);
        }
    }
    let metal = clamp(material.look.x * rough_seen.z, 0.0, 1.0);
    let rough = clamp(material.look.y * rough_seen.y, 0.045, 1.0);

    let facing = clamp(dot(normal, to_eye), 0.001, 1.0);
    let dull = base.xyz * (1.0 - metal);
    let shine = mix(vec3<f32>(0.04), base.xyz, metal);
    // How much of the room is mirrored, as Karis measured it.
    let r = rough * vec4<f32>(-1.0, -0.0275, -0.572, 0.022) + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * facing)) * r.x + r.y;
    let mirrored = shine * (-1.04 * a + r.z) + 1.04 * a + r.w;
    var light = dull * (0.56 + 0.4 * normal.y + 0.04 * normal.y * normal.y) + room(reflect(-to_eye, normal), rough) * mirrored;
    light *= shade_seen;

    let lamp = vec3<f32>(0.351, 0.783, 0.513);
    let share = clamp(dot(normal, lamp), 0.0, 1.0);
    if (share > 0.0) {
        let middle = normalize(lamp + to_eye);
        let h = clamp(dot(normal, middle), 0.0, 1.0);
        let a2 = rough * rough * rough * rough;
        let d = h * h * (a2 - 1.0) + 1.0;
        let k = (rough + 1.0) * (rough + 1.0) / 8.0;
        let hidden = 0.25 / ((share * (1.0 - k) + k) * (facing * (1.0 - k) + k));
        let edge_on = pow(1.0 - clamp(dot(middle, to_eye), 0.0, 1.0), 5.0);
        let glance = shine + (vec3<f32>(1.0) - shine) * edge_on;
        light += (dull + glance * (a2 / (d * d)) * hidden) * share * 0.55;
    }
    return vec4<f32>(colour_of(light + glow) * alpha, alpha);
}

// Lines and points, which have no side that light could fall on.
fn unlit(in: Out) -> vec4<f32> {
    var c = place.tint;
    if (place.how.z > 0.5) {
        c *= in.colour;
    }
    return vec4<f32>(c.xyz * c.w, c.w);
}

@fragment
fn plain(in: Out) -> @location(0) vec4<f32> {
    return unlit(in);
}

@fragment
fn round(in: Out) -> @location(0) vec4<f32> {
    if (dot(in.uv, in.uv) > 1.0) {
        discard;
    }
    return unlit(in);
}
