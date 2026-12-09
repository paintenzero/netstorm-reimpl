// Composites the 1x UI canvas over the battle. The UI camera blends into a
// transparent target, so the canvas holds premultiplied colour; dividing by
// alpha before the ordinary alpha blend keeps translucent fills exact.
@group(2) @binding(0) var canvas: texture_2d<f32>;
@group(2) @binding(1) var canvas_sampler: sampler;

@fragment
fn fragment(@location(2) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let c = textureSample(canvas, canvas_sampler, uv);
    if c.a <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, c.a);
}
