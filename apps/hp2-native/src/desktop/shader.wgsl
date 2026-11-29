// hp2-native presenter: draws the 512 x 240 framebuffer of raw 16-bit words into the current
// viewport with nearest-neighbour sampling. Each texel is read with textureLoad (no filtering);
// red/green/blue are bits 0-4/5-9/10-14, each 5-bit value v becomes (v << 3) | (v >> 2) (the
// prototype's presentation policy), alpha is 1.0. Bit 15 is not used.

@group(0) @binding(0) var frame_words: texture_2d<u32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    // (0, 0) at the top-left corner of the viewport, (1, 1) at the bottom-right corner.
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the viewport: vertices 0, 1, 2 at uv (0, 0), (2, 0), (0, 2).
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOutput;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn expand5(v: u32) -> u32 {
    return (v << 3u) | (v >> 2u);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = textureDimensions(frame_words);
    let texel = min(vec2<u32>(in.uv * vec2<f32>(size)), size - vec2<u32>(1u, 1u));
    let word = textureLoad(frame_words, texel, 0).r;
    let red = expand5(word & 31u);
    let green = expand5((word >> 5u) & 31u);
    let blue = expand5((word >> 10u) & 31u);
    return vec4<f32>(f32(red) / 255.0, f32(green) / 255.0, f32(blue) / 255.0, 1.0);
}

// RGB24 movies retain their eight-bit source channels in an integer RGBA texture.
@fragment
fn fs_rgb24(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = textureDimensions(frame_words);
    let texel = min(vec2<u32>(in.uv * vec2<f32>(size)), size - vec2<u32>(1u,1u));
    return vec4<f32>(vec3<f32>(textureLoad(frame_words,texel,0).rgb)/255.0,1.0);
}
