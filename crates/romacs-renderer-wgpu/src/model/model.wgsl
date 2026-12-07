// Native model view: depth-tested mesh pass, translucent ghost pass and
// 1x1 pick pass (design §4.5, §5.4).
//
// Each mesh has a display record: its colour and its mode (visible, ghost or
// hidden) and whether it can be picked. Each pass's vertex entry keeps only
// the meshes it draws and moves every other triangle outside the clip
// volume, so the rasteriser drops it without a fragment discard.
//
// Vertex pulling from storage buffers: the face id is vertex_index / 3, so no
// PRIMITIVE_INDEX feature is needed. Camera, lighting and highlight rules
// follow canvas-3d (render.py), which stored Gnosis views were authored
// against.

// One highlight layer: its colour and what it paints.
struct Layer {
    colour: vec4<f32>,
    // x: painted whole mesh + 1 (0 none); y: point mesh + 1 (0 none);
    // z: 1 when the region marks naming this layer apply.
    paint: vec4<f32>,
    // Point: xyz centre and w radius, in the normalised frame.
    point: vec4<f32>,
};

// Must match MAX_GPU_LAYERS in gpu.rs.
const MAX_LAYERS: u32 = 8u;

struct Camera {
    // Rows of R = Ry(yaw) * Rx(pitch); w unused.
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
    // xy: zoom * 0.8 * fit; zw unused.
    scale: vec4<f32>,
    // Sub-texel pick projection: clip.xy = (q.xy * scale - pick.xy) * pick.zw.
    // xy: NDC centre of the picked texel; zw: texture size in texels.
    // The colour pass uses (0, 0, 1, 1).
    pick: vec4<f32>,
    // xyz: the point the camera looks at (the view's target), in the
    // normalised frame; w unused.
    focus: vec4<f32>,
    // x: number of layers in use. Later layers win where they overlap.
    count: vec4<f32>,
    layers: array<Layer, MAX_LAYERS>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<storage, read> positions: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> indices: array<u32>;
// xyz: unit face normal; w: mesh index.
@group(0) @binding(3) var<storage, read> faces: array<vec4<f32>>;
// Four bits per global face: 1 + the last region layer listing it, or 0.
@group(0) @binding(4) var<storage, read> marks: array<u32>;

// One mesh's display: sRGB colour (alpha used by ghosts); flags x is the
// mode, y is 1 when a click may land on it.
struct MeshDisplay {
    colour: vec4<f32>,
    flags: vec4<u32>,
};

// Must match DISPLAY_SLOTS in gpu.rs (MODEL_MAX_MESHES).
const MAX_MESHES: u32 = 255u;
const VISIBLE: u32 = 0u;
const GHOST: u32 = 1u;
const HIDDEN: u32 = 2u;

@group(0) @binding(5) var<uniform> display: array<MeshDisplay, MAX_MESHES>;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) @interpolate(flat) mesh: f32,
    // Unrotated normalised position (canvas-3d `normalized_point`).
    @location(2) pos: vec3<f32>,
    @location(3) @interpolate(flat) face: u32,
};

fn rotate(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(camera.r0.xyz, v), dot(camera.r1.xyz, v), dot(camera.r2.xyz, v));
}

fn mesh_display(mesh: f32) -> MeshDisplay {
    return display[min(u32(mesh + 0.5), MAX_MESHES - 1u)];
}

// Vertex `vertex`, or a point outside the clip volume when its mesh is not
// drawn by this pass (all three corners of a triangle share the mesh).
// Furthest camera-space depth of the unit sphere, either way: 1 past a
// target whose coordinates are each within 2 (MODEL_MAX_TARGET), at most
// 1 + 2 * sqrt(3), about 4.46.
const DEPTH_REACH: f32 = 4.5;

fn project(vertex: u32, keep: bool) -> VertexOut {
    let face_id = vertex / 3u;
    let face = faces[face_id];
    let p = positions[indices[vertex]].xyz;
    let q = rotate(p - camera.focus.xyz);
    var out: VertexOut;
    let xy = (q.xy * camera.scale.xy - camera.pick.xy) * camera.pick.zw;
    out.clip = vec4<f32>(xy, 0.5 - q.z * (0.5 / DEPTH_REACH), 1.0);
    if (!keep) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.normal = rotate(face.xyz);
    out.mesh = face.w;
    out.pos = p;
    out.face = face_id;
    return out;
}

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> VertexOut {
    let shown = mesh_display(faces[vertex / 3u].w);
    return project(vertex, shown.flags.x == VISIBLE);
}

@vertex
fn vs_ghost(@builtin(vertex_index) vertex: u32) -> VertexOut {
    let shown = mesh_display(faces[vertex / 3u].w);
    return project(vertex, shown.flags.x == GHOST);
}

@vertex
fn vs_pick(@builtin(vertex_index) vertex: u32) -> VertexOut {
    let shown = mesh_display(faces[vertex / 3u].w);
    return project(vertex, shown.flags.x != HIDDEN && shown.flags.y != 0u);
}

// canvas-3d wrote these values straight into an RGBA8 texture; the surface
// texture is sRGB, so decode first and the stored bytes match canvas-3d.
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn is_mesh(mesh: f32, plus_one: f32) -> bool {
    return plus_one > 0.5 && abs(mesh + 1.0 - plus_one) < 0.5;
}

// The lit colour of a fragment: its mesh's colour, unless a highlight
// layer covers it.
fn shade(in: VertexOut) -> vec3<f32> {
    let light = 0.28 + 0.72 * abs(dot(normalize(in.normal), normalize(vec3<f32>(-0.4, 0.6, 1.0))));
    let region = (marks[in.face / 8u] >> ((in.face % 8u) * 4u)) & 15u;
    let count = min(u32(camera.count.x + 0.5), MAX_LAYERS);
    var colour = mesh_display(in.mesh).colour.rgb;
    // The last layer covering this fragment wins.
    for (var k = 0u; k < count; k = k + 1u) {
        let i = count - 1u - k;
        let layer = camera.layers[i];
        var marked = is_mesh(in.mesh, layer.paint.x);
        if (is_mesh(in.mesh, layer.paint.y)) {
            marked = marked || distance(in.pos, layer.point.xyz) <= layer.point.w;
        }
        if (layer.paint.z > 0.5) {
            marked = marked || region == i + 1u;
        }
        if (marked) {
            colour = layer.colour.rgb;
            break;
        }
    }
    return srgb_to_linear(colour * light);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(shade(in), 1.0);
}

@fragment
fn fs_ghost(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(shade(in), mesh_display(in.mesh).colour.a);
}

struct PickOut {
    // (mesh + 1, global face + 1); 0 is background.
    @location(0) ids: vec2<u32>,
};

@fragment
fn fs_pick(in: VertexOut) -> PickOut {
    var out: PickOut;
    out.ids = vec2<u32>(u32(in.mesh + 0.5) + 1u, in.face + 1u);
    return out;
}
