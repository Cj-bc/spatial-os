shader_type spatial;
render_mode unshaded, cull_disabled, depth_draw_never, shadows_disabled;
#include "occlusion.gdshaderinc"

// A decoration the compositor asks for, drawn by its style as the TypeScript
// renderer does: a thin rounded outline, a mottled plate, a heavier L at a
// resize corner, or a solid fill. Sizes are in metres so lines keep their width.
uniform vec2 size;
uniform vec3 tint : source_color;
uniform float opacity;
// 0 solid, 1 outline, 2 mottled, 3 corner, in the order of the WIT enum.
uniform int style;

const float RADIUS = 0.025;
const float STROKE = 0.005;
const float CORNER_STROKE = 0.012;

// Signed distance to a box of half size b with corners rounded by r: negative inside.
float box(vec2 p, vec2 b, float r) {
	vec2 q = abs(p) - b + r;
	return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// 1 within w inside the edge d = 0, smoothed over a pixel on both sides.
float band(float d, float w) {
	float aa = max(fwidth(d), 1e-5);
	return smoothstep(-w - aa, -w, d) * (1.0 - smoothstep(-aa, 0.0, d));
}

float hash(vec2 p) {
	return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

float noise(vec2 p) {
	vec2 i = floor(p);
	vec2 f = fract(p);
	vec2 u = f * f * (3.0 - 2.0 * f);
	return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0)), u.x), u.y);
}

// Blotches a few centimetres across, in the plate's own metres so they stay put as it moves.
float mottle(vec2 p) {
	p *= 18.0;
	return 0.55 * noise(p) + 0.3 * noise(p * 2.1 + 3.7) + 0.15 * noise(p * 4.3 + 9.1);
}

void fragment() {
	// Metres from the centre, with y up as the compositor lays it out.
	vec2 local = vec2(UV.x - 0.5, 0.5 - UV.y) * size;
	vec2 half_size = size * 0.5;
	float r = min(RADIUS, min(half_size.x, half_size.y));
	float a = 1.0;
	if (style == 1 || style == 2) {
		float d = box(local, half_size, r);
		a = band(d, STROKE);
		if (style == 2) {
			float aa = max(fwidth(d), 1e-5);
			float inside = 1.0 - smoothstep(-aa, 0.0, d);
			a = max(a, inside * mix(0.06, 0.32, smoothstep(0.3, 0.75, mottle(local))));
		}
	} else if (style == 3) {
		// The top-right corner of a box twice as large, with this square in its
		// corner, so the L meets the outline it marks.
		a = band(box(local + half_size, size, r), CORNER_STROKE);
	}
	a *= opacity;
	ALBEDO = tint;
	ALPHA = a * REAL_VISIBILITY;
	if (ALPHA < 0.004) discard;
}
