// Document surfaces (renderer/documents.rs): page pictures and the
// translucent tints over them. Positions arrive in clip space.

struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@group(0) @binding(0)
var page: texture_2d<f32>;
@group(0) @binding(1)
var page_sampler: sampler;

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4<f32>(in.position, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

// A page is opaque, whatever its alpha bytes say.
@fragment
fn fs_page(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(page, page_sampler, in.uv).rgb, 1.0);
}

// A tint's colour is linear with straight alpha; the pipeline blends it.
@fragment
fn fs_tint(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
