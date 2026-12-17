struct Frame {
    // x, y viewport in logical pixels; z pixels per logical pixel; w 1 when the target encodes sRGB.
    viewport: vec4<f32>,
    // xyz direction toward the light, w intensity.
    light: vec4<f32>,
    light_color: vec4<f32>,
    // Takes Earth-fixed unit vectors to clip space.
    globe: mat4x4<f32>,
    globe_inverse: mat4x4<f32>,
    // x how far the map has turned into a globe, y the horizon's dot product with camera_dir,
    // z cosine of the center's latitude, w the globe's radius in world pixels.
    globe_params: vec4<f32>,
    camera_dir: vec4<f32>,
    // Premultiplied colors of the atmosphere at the limb and of space beyond it.
    halo: vec4<f32>,
    space: vec4<f32>,
    // x exaggeration, y the exaggerated height in meters drawn at z 0, z world pixels per meter,
    // w 1 when the ground is raised.
    terrain: vec4<f32>,
    // Clip space to world pixels.
    inverse: mat4x4<f32>,
    sky_color: vec4<f32>,
    horizon_color: vec4<f32>,
    fog_color: vec4<f32>,
    // x sky-horizon-blend, y horizon-fog-blend, z fog-ground-blend, w the distance fog fills.
    sky: vec4<f32>,
};

struct Draw {
    matrix: mat4x4<f32>,
    // Premultiplied color, used unless the vertex carries its own.
    color: vec4<f32>,
    // x 1 to use the vertex color, y opacity, z tile units per logical pixel, w width or radius.
    params: vec4<f32>,
    // Line: x gap width, y offset, z blur, w dash count. Circle: x stroke width, y blur.
    extra: vec4<f32>,
    // Circle stroke color, premultiplied; for patterns, the sprite's texel rectangle in the sheet.
    color2: vec4<f32>,
    // Patterns: xy the sprite's size in logical pixels, zw the tile's origin in pixels wrapped to it.
    dash0: vec4<f32>,
    // Extrusion patterns: x tile units per logical pixel.
    dash1: vec4<f32>,
    // The tile's Mercator origin, 0 to 1 across the world, and the size of one tile unit.
    tile: vec4<f32>,
    // Where the tile sits in its heights texture: xy the offset, z the scale, w the texture's
    // size in samples, 0 without heights.
    dem: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> draw: Draw;
@group(2) @binding(0) var tex: texture_2d<f32>;
@group(2) @binding(1) var tex_sampler: sampler;
// Meters, inside a one-sample border.
@group(3) @binding(0) var heights: texture_2d<f32>;

const EXTENT: f32 = 4096.0;

// The height at `uv`, 0 to 1 across the heights tile, between the four nearest samples.
fn height_at(uv: vec2<f32>) -> f32 {
    let size = draw.dem.w;
    let p = clamp(uv * size - 0.5, vec2(-1.0), vec2(size)) + 1.0;
    let p0 = floor(p);
    let f = p - p0;
    let last = vec2(i32(size) + 1);
    let i0 = min(vec2<i32>(p0), last);
    let i1 = min(i0 + vec2(1), last);
    let a = textureLoad(heights, i0, 0).r;
    let b = textureLoad(heights, vec2(i1.x, i0.y), 0).r;
    let c = textureLoad(heights, vec2(i0.x, i1.y), 0).r;
    let d = textureLoad(heights, i1, 0).r;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// The world z of the raised ground under a point in tile units, which stands at sea level until
// its heights load; 0 where the ground is flat.
fn ground_z(pos: vec2<f32>) -> f32 {
    if frame.terrain.w < 0.5 {
        return 0.0;
    }
    var h = 0.0;
    if draw.dem.w > 0.0 {
        h = height_at(draw.dem.xy + pos / EXTENT * draw.dem.z);
    }
    return (h * frame.terrain.x - frame.terrain.y) * frame.terrain.z;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(high, low, c <= vec3(0.04045));
}

// Colors are premultiplied sRGB; a target that encodes sRGB itself needs linear values.
fn finish(c: vec4<f32>) -> vec4<f32> {
    if frame.viewport.w < 0.5 || c.a <= 0.0 {
        return c;
    }
    return vec4(to_linear(c.rgb / c.a) * c.a, c.a);
}

fn base_color(vertex_color: vec4<f32>) -> vec4<f32> {
    let c = select(draw.color, vertex_color, draw.params.x > 0.5);
    return c * draw.params.y;
}

// ---- Patterns ----

// The pattern's color at `t`, 0 to 1 across one repeat, premultiplied.
fn pattern_at(t: vec2<f32>) -> vec4<f32> {
    let uv = mix(draw.color2.xy, draw.color2.zw, fract(t));
    let c = textureSampleLevel(tex, tex_sampler, uv, 0.0);
    return vec4(c.rgb * c.a, c.a);
}

// ---- Projection ----

const PI: f32 = 3.141592653589793;

fn tile_latitude(pos: vec2<f32>) -> f32 {
    let y = draw.tile.y + pos.y * draw.tile.z;
    if y <= 0.0 {
        return PI / 2.0;
    }
    if y >= 1.0 {
        return -PI / 2.0;
    }
    return atan(sinh(PI * (1.0 - 2.0 * y)));
}

fn globe_unit(pos: vec2<f32>) -> vec3<f32> {
    let lng = (draw.tile.x + pos.x * draw.tile.z) * 2.0 * PI - PI;
    let lat = tile_latitude(pos);
    return vec3(cos(lat) * cos(lng), cos(lat) * sin(lng), sin(lat));
}

// Depth runs from the point under the camera to the horizon, so the far side is clipped.
fn globe_clip(unit: vec3<f32>) -> vec4<f32> {
    var clip = frame.globe * vec4(unit, 1.0);
    let horizon = frame.globe_params.y;
    let facing = (dot(unit, frame.camera_dir.xyz) - horizon) / max(1.0 - horizon, 1e-6);
    clip.z = (1.0 - facing) * clip.w;
    return clip;
}

// Mercator and the globe, blended by how far the map has turned into a globe.
fn tile_clip(pos: vec2<f32>) -> vec4<f32> {
    let plane = draw.matrix * vec4(pos, ground_z(pos), 1.0);
    let t = frame.globe_params.x;
    if t <= 0.0 {
        return plane;
    }
    return mix(plane, globe_clip(globe_unit(pos)), t);
}

// Tile units shrink on the globe away from the center's latitude, as Mercator stretches them.
fn globe_stretch(pos: vec2<f32>) -> f32 {
    let t = frame.globe_params.x;
    if t <= 0.0 {
        return 1.0;
    }
    return mix(1.0, frame.globe_params.z / max(cos(tile_latitude(pos)), 0.01), t);
}

// ---- Stencil masks and background ----

struct PlainOut {
    // Masks and the draws they clip must land on the same pixels.
    @invariant @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_mask(@location(0) pos: vec2<f32>) -> PlainOut {
    var out: PlainOut;
    out.clip = tile_clip(pos);
    return out;
}

@vertex
fn vs_screen(@builtin(vertex_index) index: u32) -> PlainOut {
    let x = f32(index & 1u) * 4.0 - 1.0;
    let y = f32(index >> 1u) * 4.0 - 1.0;
    var out: PlainOut;
    out.clip = vec4(x, y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_solid() -> @location(0) vec4<f32> {
    return finish(draw.color * draw.params.y);
}

// ---- Fill ----

struct FillOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_fill(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> FillOut {
    var out: FillOut;
    out.clip = tile_clip(pos);
    out.color = base_color(color);
    return out;
}

@fragment
fn fs_fill(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return finish(color);
}

struct FillPatternOut {
    @invariant @builtin(position) clip: vec4<f32>,
    // Logical pixels from a world point where the pattern repeats.
    @location(0) at: vec2<f32>,
};

@vertex
fn vs_fill_pattern(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> FillPatternOut {
    var out: FillPatternOut;
    out.clip = tile_clip(pos);
    out.at = draw.dash0.zw + pos / draw.params.z;
    return out;
}

@fragment
fn fs_fill_pattern(@location(0) at: vec2<f32>) -> @location(0) vec4<f32> {
    return finish(pattern_at(at / draw.dash0.xy) * draw.params.y);
}

// ---- Line ----

struct LineOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    // x distance along the line in widths, y across it in pixels from the center, z half width.
    @location(1) data: vec3<f32>,
    // How far along the whole line, 0 to 1.
    @location(2) progress: f32,
};

@vertex
fn vs_line(
    @location(0) pos: vec2<f32>,
    @location(1) extrude: vec2<f32>,
    @location(2) data: vec4<f32>,
    @location(3) color: vec4<f32>,
) -> LineOut {
    let units = draw.params.z;
    let width = select(draw.params.w, data.z, data.z > 0.0);
    let gap = draw.extra.x;
    // With a gap, the line becomes two strokes on either side of it.
    let half = select(width / 2.0, gap / 2.0 + width, gap > 0.0);
    // One device pixel more on each side leaves room for the antialiased edge.
    let outset = half + 1.0 / frame.viewport.z;
    let p = pos + extrude * outset * units * globe_stretch(pos);
    var out: LineOut;
    out.clip = tile_clip(p);
    out.color = base_color(color);
    out.data = vec3(data.x / max(width * units, 1e-6), data.y * outset, half);
    out.progress = data.w;
    return out;
}

fn dash_at(i: u32) -> f32 {
    if i < 4u {
        return draw.dash0[i];
    }
    return draw.dash1[i - 4u];
}

// How much of the pixel the line covers, 0 in a dash's gap.
fn line_coverage(data: vec3<f32>, dashed: bool) -> f32 {
    var alpha = 1.0;
    let across = abs(data.y);
    let gap = draw.extra.x;
    // Edges fade over one device pixel, widened by the style's blur, centered on the true edge.
    let blur = max(draw.extra.z, 1.0 / frame.viewport.z);
    if gap > 0.0 {
        alpha = clamp((across - gap / 2.0) / blur + 0.5, 0.0, 1.0);
    }
    alpha *= clamp((data.z - across) / blur + 0.5, 0.0, 1.0);
    let count = u32(draw.extra.w);
    if dashed && count > 1u {
        var total = 0.0;
        for (var i = 0u; i < count; i++) {
            total += dash_at(i);
        }
        if total > 0.0 {
            let t = data.x - floor(data.x / total) * total;
            var start = 0.0;
            var on = false;
            for (var i = 0u; i < count; i++) {
                let end = start + dash_at(i);
                if t >= start && t < end {
                    on = i % 2u == 0u;
                }
                start = end;
            }
            if !on {
                return 0.0;
            }
        }
    }
    return alpha;
}

@fragment
fn fs_line(@location(0) color: vec4<f32>, @location(1) data: vec3<f32>) -> @location(0) vec4<f32> {
    let alpha = line_coverage(data, true);
    if alpha <= 0.0 {
        discard;
    }
    return finish(color * alpha);
}

// The gradient's colors along the line, premultiplied, 256 texels from start to end.
@fragment
fn fs_line_gradient(
    @location(0) color: vec4<f32>,
    @location(1) data: vec3<f32>,
    @location(2) progress: f32,
) -> @location(0) vec4<f32> {
    let alpha = line_coverage(data, true);
    if alpha <= 0.0 {
        discard;
    }
    let u = clamp(progress, 0.0, 1.0) * (255.0 / 256.0) + 0.5 / 256.0;
    let c = textureSampleLevel(tex, tex_sampler, vec2(u, 0.5), 0.0);
    return finish(c * draw.params.y * alpha);
}

// The pattern repeats along the line, scaled so that its height is the line's width.
@fragment
fn fs_line_pattern(@location(0) color: vec4<f32>, @location(1) data: vec3<f32>) -> @location(0) vec4<f32> {
    let alpha = line_coverage(data, false);
    if alpha <= 0.0 {
        discard;
    }
    let size = draw.dash0.xy;
    let t = vec2(data.x * size.y / size.x, clamp(data.y / (2.0 * data.z) + 0.5, 0.0, 1.0));
    return finish(pattern_at(t) * draw.params.y * alpha);
}

// ---- Circle ----

struct CircleOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    // xy position within the quad in pixels, z radius, w stroke width.
    @location(1) data: vec4<f32>,
};

@vertex
fn vs_circle(
    @location(0) pos: vec2<f32>,
    @location(1) corner: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) data: vec4<f32>,
) -> CircleOut {
    let radius = select(draw.params.w, data.x, data.x > 0.0);
    let stroke = draw.extra.x;
    let extent = radius + stroke + 1.0;
    var clip = tile_clip(pos);
    clip = vec4(clip.xy + corner * extent * 2.0 / frame.viewport.xy * clip.w, clip.zw);
    var out: CircleOut;
    out.clip = clip;
    out.color = base_color(color);
    out.data = vec4(corner * extent, radius, stroke);
    return out;
}

@fragment
fn fs_circle(@location(0) color: vec4<f32>, @location(1) data: vec4<f32>) -> @location(0) vec4<f32> {
    let d = length(data.xy);
    let radius = data.z;
    let stroke = data.w;
    let aa = 1.0 / frame.viewport.z;
    let blur = max(draw.extra.y * radius, aa);
    let outer = clamp((radius + stroke - d) / blur + 0.5, 0.0, 1.0);
    if outer <= 0.0 {
        discard;
    }
    let inside = clamp((radius - d) / aa + 0.5, 0.0, 1.0);
    let stroke_color = draw.color2 * draw.params.y;
    let c = select(color, mix(stroke_color, color, inside), stroke > 0.0);
    return finish(c * outer);
}

// ---- Raster ----

struct RasterOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_raster(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>) -> RasterOut {
    var out: RasterOut;
    out.clip = tile_clip(pos);
    out.uv = uv;
    return out;
}

@fragment
fn fs_raster(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    var c = textureSample(tex, tex_sampler, uv);
    // x brightness min, y brightness max, z saturation, w contrast.
    let adjust = draw.extra;
    var rgb = c.rgb;
    let gray = (rgb.r + rgb.g + rgb.b) / 3.0;
    if adjust.z > 0.0 {
        rgb = rgb + (gray - rgb) * (1.0 - 1.0 / (1.001 - adjust.z));
    } else {
        rgb = rgb + (gray - rgb) * -adjust.z;
    }
    let contrast = select(1.0 / (1.0 - adjust.w), 1.0 + adjust.w, adjust.w <= 0.0);
    rgb = (rgb - 0.5) * contrast + 0.5;
    rgb = mix(vec3(adjust.x), vec3(adjust.y), rgb);
    let a = c.a * draw.params.y;
    return finish(vec4(clamp(rgb, vec3(0.0), vec3(1.0)) * a, a));
}

// ---- Hillshade ----

// MapLibre's hillshade over the slopes its prepare pass encodes in red and green.
@fragment
fn fs_hillshade(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let pixel = textureSample(tex, tex_sampler, uv);
    let deriv = (pixel.rg - 128.0 / 255.0) * 8.0;
    // params: x method, y exaggeration, z azimuth, w altitude, both in radians.
    let method = u32(draw.params.x);
    let exaggeration = draw.params.y;
    let shadow = draw.color;
    let highlight = draw.color2;
    let accent = draw.dash0;
    let azimuth = draw.params.z + PI;
    var c: vec4<f32>;
    if method == 0u {
        let slope = atan(0.625 * length(deriv));
        let aspect = hillshade_aspect(deriv);
        let base = 1.875 - exaggeration * 1.75;
        let max_value = 0.5 * PI;
        var scaled = slope;
        if exaggeration != 0.5 {
            scaled = ((pow(base, slope) - 1.0) / (pow(base, max_value) - 1.0)) * max_value;
        }
        let strength = clamp(exaggeration * 2.0, 0.0, 1.0);
        let accent_color = (1.0 - cos(scaled)) * accent * strength;
        let shade = abs((((aspect + azimuth) / PI + 0.5) % 2.0 + 2.0) % 2.0 - 1.0);
        let shade_color = mix(shadow, highlight, shade) * sin(scaled) * strength;
        c = accent_color * (1.0 - shade_color.a) + shade_color;
    } else {
        let d = deriv * exaggeration * 2.0;
        let cos_az = cos(azimuth);
        let sin_az = sin(azimuth);
        let cos_alt = cos(draw.params.w);
        let sin_alt = sin(draw.params.w);
        let lit = (sin_alt - (d.y * cos_az * cos_alt - d.x * sin_az * cos_alt)) / sqrt(1.0 + dot(d, d));
        if method == 1u {
            let cang = clamp(acos(clamp(lit, -1.0, 1.0)), 0.0, PI / 2.0);
            let steep = atan(length(d)) * 4.0 / PI / PI;
            c = shadow * cang * steep + highlight * (PI / 2.0 - cang) * steep;
        } else if method == 2u {
            let aspect = hillshade_aspect(d);
            let slope = atan(length(d)) * 2.0 / PI;
            let facing = 1.0 - abs((((aspect + azimuth) / PI + 0.5) % 2.0 + 2.0) % 2.0 - 1.0);
            c = shadow * slope * facing + highlight * slope * (1.0 - facing);
        } else {
            let shade = clamp(lit, 0.0, 1.0);
            c = select(shadow * (1.0 - 2.0 * shade), highlight * (2.0 * shade - 1.0), shade > 0.5);
        }
    }
    return finish(c * draw.extra.x);
}

fn hillshade_aspect(deriv: vec2<f32>) -> f32 {
    if deriv.x != 0.0 {
        return atan2(deriv.y, -deriv.x);
    }
    return PI / 2.0 * select(-1.0, 1.0, deriv.y > 0.0);
}

// ---- Color relief ----

// params: y opacity, z and w the elevations at the ramp's two ends.
@fragment
fn fs_color_relief(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let h = height_at(uv);
    let span = max(draw.params.w - draw.params.z, 1e-6);
    let t = clamp((h - draw.params.z) / span, 0.0, 1.0);
    let c = textureSampleLevel(tex, tex_sampler, vec2(t * (1023.0 / 1024.0) + 0.5 / 1024.0, 0.5), 0.0);
    return finish(c * draw.params.y);
}

// ---- Terrain ----

struct GroundOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) distance: f32,
};

// params.w is how far skirts hang below the tile's edges, in world pixels.
@vertex
fn vs_ground(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) skirt: f32,
) -> GroundOut {
    var out: GroundOut;
    out.clip = draw.matrix * vec4(pos, ground_z(pos) - skirt * draw.params.w, 1.0);
    out.uv = uv;
    out.distance = out.clip.w;
    return out;
}

@fragment
fn fs_ground(@location(0) uv: vec2<f32>, @location(1) distance: f32) -> @location(0) vec4<f32> {
    var c = textureSample(tex, tex_sampler, uv);
    if frame.sky.w > 0.0 {
        let fog = smoothstep(frame.sky.z, 1.0, distance / frame.sky.w);
        c = vec4(mix(c.rgb, frame.fog_color.rgb * c.a, fog), c.a);
    }
    return finish(c);
}

// The sky above the horizon and fog below it, where no ground has drawn.
@fragment
fn fs_sky(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = frame.viewport.xy * frame.viewport.z;
    let ndc = vec2(position.x / size.x * 2.0 - 1.0, 1.0 - position.y / size.y * 2.0);
    let near = frame.inverse * vec4(ndc, 0.0, 1.0);
    let far = frame.inverse * vec4(ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w - near.xyz / near.w);
    let angle = asin(clamp(dir.z, -1.0, 1.0));
    let sky = mix(frame.horizon_color, frame.sky_color, clamp(angle / max(frame.sky.x * 0.6, 1e-3), 0.0, 1.0));
    let below = mix(frame.fog_color, frame.horizon_color, clamp(1.0 + angle / max(frame.sky.y * 0.2, 1e-3), 0.0, 1.0));
    return finish(select(below, sky, angle >= 0.0));
}

// ---- Fill extrusion ----

struct ExtrusionOut {
    // The depth prepass and the color pass must compute identical depths for the equal test.
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    // Logical pixels across a roof from a world point, or along a wall and up it.
    @location(1) at: vec2<f32>,
};

@vertex
fn vs_extrusion(
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
) -> ExtrusionOut {
    // params.z is world pixels per meter, the unit the tile matrix leaves z in.
    let p = vec3(pos.xy, pos.z * draw.params.z + ground_z(pos.xy));
    var out: ExtrusionOut;
    out.clip = draw.matrix * vec4(p, 1.0);
    let t = frame.globe_params.x;
    if t > 0.0 {
        let lift = 1.0 + p.z / frame.globe_params.w;
        out.clip = mix(out.clip, frame.globe * vec4(globe_unit(p.xy) * lift, 1.0), t);
    }
    let c = select(draw.color, color, draw.params.x > 0.5);
    // MapLibre's fill-extrusion lighting, with a wall's base taken as 0 m unless it is raised.
    let roof = normal.z > 0.5;
    let n = select(vec3(normal.xy, 0.0), vec3(0.0, 0.0, 1.0), roof);
    let intensity = frame.light.w;
    let luminance = dot(c.rgb, vec3(0.2126, 0.7152, 0.0722));
    var shade = mix(
        1.0 - intensity,
        max(1.0 - luminance + intensity, 1.0),
        clamp(dot(n, frame.light.xyz), 0.0, 1.0),
    );
    if !roof && draw.extra.x > 0.5 {
        let top = normal.z > 0.1;
        let raised = select(0.0, 1.0, pos.z > 0.0);
        let gradient = select(raised, sqrt(pos.z / 150.0), top);
        shade *= clamp(gradient, mix(0.7, 0.98, 1.0 - intensity), 1.0);
    }
    let floor = mix(vec3(0.0), vec3(0.3), 1.0 - frame.light_color.rgb);
    let lit = clamp(c.rgb * shade * frame.light_color.rgb, floor, vec3(1.0));
    let a = c.a * draw.params.y;
    out.color = vec4(lit * a, a);
    let units = draw.dash1.x;
    let along = dot(pos.xy, vec2(-normal.y, normal.x)) / max(units, 1e-6);
    out.at = select(vec2(along, -p.z), draw.dash0.zw + pos.xy / max(units, 1e-6), roof);
    return out;
}

@fragment
fn fs_extrusion(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return finish(color);
}

// `color` is the lighting on a white surface, which tints the pattern.
@fragment
fn fs_extrusion_pattern(
    @location(0) color: vec4<f32>,
    @location(1) at: vec2<f32>,
) -> @location(0) vec4<f32> {
    let p = pattern_at(at / draw.dash0.xy);
    return finish(vec4(p.rgb * color.rgb, p.a * color.a));
}

// ---- Atmosphere ----

// How far the ray through a fragment passes from the Earth's center, in Earth radii.
fn ray_miss(position: vec4<f32>) -> f32 {
    let size = frame.viewport.xy * frame.viewport.z;
    let ndc = vec2(position.x / size.x * 2.0 - 1.0, 1.0 - position.y / size.y * 2.0);
    let near = frame.globe_inverse * vec4(ndc, 0.0, 1.0);
    let far = frame.globe_inverse * vec4(ndc, 1.0, 1.0);
    let origin = near.xyz / near.w;
    let dir = normalize(far.xyz / far.w - origin);
    return length(origin - dir * dot(origin, dir));
}

@fragment
fn fs_atmosphere(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let glow = exp(-max(ray_miss(position) - 1.0, 0.0) * 14.0);
    return finish(mix(frame.space, frame.halo, glow) * frame.globe_params.x);
}

// The background covers the globe; once it starts flattening, it is larger than the screen.
@fragment
fn fs_globe_background(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if frame.globe_params.x >= 1.0 && ray_miss(position) > 1.0 {
        discard;
    }
    return finish(draw.color * draw.params.y);
}
