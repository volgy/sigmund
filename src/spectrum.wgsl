struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2., -2.) + vec2f(-1., 1.), 0., 1.), uv);
}

@group(0) @binding(0) var power: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: vec4f;

@fragment
fn fragment(in: Vertex) -> @location(0) vec4f {
    let uv = vec2f(params.x + in.uv.x * params.y, in.uv.y);
    let size = vec2i(textureDimensions(power));
    let pixel = min(size - 1, vec2i(uv * vec2f(size)));
    let db = (textureLoad(power, pixel, 0).r * 255. - 240.) / 1.5;
    let t = clamp((db - params.z) / params.w, 0., 1.);
    let sea = mix(vec3f(0.021, 0.043, 0.081), vec3f(0.067, 0.255, 0.44), smoothstep(0., 0.42, t));
    let ice = mix(sea, vec3f(0.18, 0.77, 0.86), smoothstep(0.34, 0.75, t));
    return vec4f(mix(ice, vec3f(0.99, 0.99, 0.87), smoothstep(0.71, 1., t)), 1.);
}
