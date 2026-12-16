// HDR output for cc3dsfs on Linux (Vulkan). The same picture as d3d11.hlsl:
// the screens in linear light where 1.0 = 80 nits (scRGB), with the screen
// filter of ui/filter.slint and its darkening made up for. The result goes
// out as scRGB (FP16) or, with output_pq, as HDR10 (BT.2020 primaries, PQ).
// Compiled to SPIR-V by build.rs.

struct Params {
    top_rect: vec4<f32>,     // x, y, w, h in output pixels; w = 0 when hidden
    bottom_rect: vec4<f32>,
    top_size: vec2<f32>,     // source pixels
    bottom_size: vec2<f32>,
    // Per screen, since each one may be too small for a filter.
    top_style: f32,          // 0 off, 1 LCD grid, 2 fine grid, 3 scanlines, 4 thin scanlines
    bottom_style: f32,
    edge: f32,               // darkness at a pixel edge, per axis
    peak: f32,               // display peak in scRGB units
    top_gain: f32,           // scRGB multiplier for SDR white (brightness and compensation)
    bottom_gain: f32,
    top_line: f32,           // fine grid line width, in output pixels
    bottom_line: f32,
    toast_rect: vec4<f32>,   // message text, 1:1 output pixels; w = 0 when none
    stats_rect: vec4<f32>,   // stats overlay text
    overlay_gain: f32,       // scRGB value of the text's white
    output_pq: f32,
    pad0: f32,
    pad1: f32,
};

var<immediate> p: Params;

@group(0) @binding(0) var top_tex: texture_2d<f32>;      // sRGB, so samples are linear
@group(0) @binding(1) var bottom_tex: texture_2d<f32>;
@group(0) @binding(2) var toast_tex: texture_2d<f32>;    // premultiplied RGBA
@group(0) @binding(3) var stats_tex: texture_2d<f32>;
@group(0) @binding(4) var point_sampler: sampler;

// One triangle covering the whole output.
@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// How dark a point is across one source pixel (t = 0 at the edge, 0.5 in the
// middle): 1 at the edge, 0 in the middle.
fn soft_profile(t: f32) -> f32 {
    return 0.5 + 0.5 * cos(6.2831853 * t);
}

// Fine grid: a line `line_width` output pixels wide centred on each source pixel
// boundary, snapped to whole output pixels like ui/filter.slint. `s` is the
// output pixel centre's offset into the screen, `cell` the source pixel size.
fn fine_line(s: f32, cell: f32, line_width: f32) -> f32 {
    let start = round(round(s / cell) * cell - line_width / 2.0);
    let px = floor(s);
    return select(0.0, 1.0, px >= start && px < start + line_width);
}

fn filter_weight(style: f32, source_pos: vec2<f32>, offset: vec2<f32>, cell: vec2<f32>, line_width: f32) -> f32 {
    let t = fract(source_pos);
    var dx = 0.0;
    var dy = 0.0;
    if (style < 0.5) {
        return 1.0;
    }
    if (style < 1.5) {
        dx = soft_profile(t.x);
        dy = soft_profile(t.y);
    } else if (style < 2.5) {
        dx = fine_line(offset.x, cell.x, line_width);
        dy = fine_line(offset.y, cell.y, line_width);
    } else if (style < 3.5) {
        dy = soft_profile(t.y);
    } else {
        dy = fine_line(offset.y, cell.y, line_width);
    }
    return (1.0 - p.edge * dx) * (1.0 - p.edge * dy);
}

fn inside(pos: vec2<f32>, rect: vec4<f32>) -> bool {
    return rect.z > 0.0 && pos.x >= rect.x && pos.y >= rect.y && pos.x < rect.x + rect.z && pos.y < rect.y + rect.w;
}

fn filtered(c: vec3<f32>, rect: vec4<f32>, size: vec2<f32>, style: f32, gain: f32, line_width: f32, pos: vec2<f32>) -> vec3<f32> {
    let offset = pos - rect.xy;
    let uv = offset / rect.zw;
    // The filter darkens in gamma space, like the Slint filter and the LCD
    // grid in Game Sack's footage, so in linear light it is weight^2.2.
    let w = filter_weight(style, uv * size, offset, rect.zw / size, line_width);
    return c * pow(w, 2.2) * gain;
}

// Keep highlights below the display peak with a soft knee instead of clipping.
fn roll_off(c: vec3<f32>) -> vec3<f32> {
    let knee = p.peak * 0.75;
    let range = p.peak - knee;
    let over = max(c - vec3<f32>(knee), vec3<f32>(0.0));
    let compressed = vec3<f32>(knee) + range * (vec3<f32>(1.0) - exp(-over / range));
    return select(compressed, c, c <= vec3<f32>(knee));
}

// scRGB (BT.709, 1.0 = 80 nits) to HDR10: BT.2020 primaries, PQ.
fn to_pq(c: vec3<f32>) -> vec3<f32> {
    let bt2020 = mat3x3<f32>(
        vec3<f32>(0.6274040, 0.0690970, 0.0163916),
        vec3<f32>(0.3292820, 0.9195400, 0.0880132),
        vec3<f32>(0.0433136, 0.0113612, 0.8955950),
    ) * c;
    let y = clamp(bt2020 * (80.0 / 10000.0), vec3<f32>(0.0), vec3<f32>(1.0));
    let m1 = 0.1593017578125;
    let m2 = 78.84375;
    let c1 = 0.8359375;
    let c2 = 18.8515625;
    let c3 = 18.6875;
    let ym = pow(y, vec3<f32>(m1));
    return pow((c1 + c2 * ym) / (1.0 + c3 * ym), vec3<f32>(m2));
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let pos = frag.xy;
    var c = vec3<f32>(0.0);
    if (inside(pos, p.top_rect)) {
        let s = textureSampleLevel(top_tex, point_sampler, (pos - p.top_rect.xy) / p.top_rect.zw, 0.0).rgb;
        c = filtered(s, p.top_rect, p.top_size, p.top_style, p.top_gain, p.top_line, pos);
    } else if (inside(pos, p.bottom_rect)) {
        let s = textureSampleLevel(bottom_tex, point_sampler, (pos - p.bottom_rect.xy) / p.bottom_rect.zw, 0.0).rgb;
        c = filtered(s, p.bottom_rect, p.bottom_size, p.bottom_style, p.bottom_gain, p.bottom_line, pos);
    }
    // Message and stats text over the game, like the Slint window's.
    if (inside(pos, p.toast_rect)) {
        let t = textureLoad(toast_tex, vec2<i32>(pos - p.toast_rect.xy), 0);
        c = c * (1.0 - t.a) + t.rgb * p.overlay_gain;
    }
    if (inside(pos, p.stats_rect)) {
        let t = textureLoad(stats_tex, vec2<i32>(pos - p.stats_rect.xy), 0);
        c = c * (1.0 - t.a) + t.rgb * p.overlay_gain;
    }
    c = roll_off(c);
    if (p.output_pq > 0.5) {
        return vec4<f32>(to_pq(c), 1.0);
    }
    return vec4<f32>(c, 1.0);
}
