shader_type spatial;
render_mode unshaded, cull_disabled, depth_draw_never, shadows_disabled;
#include "occlusion.gdshaderinc"

uniform vec2 extent;
uniform float arm;
uniform bool plate;
uniform float focus;
uniform float held;
uniform vec2 cursor;

float rounded_box(vec2 p, vec2 half_size, float r) {
	vec2 q = abs(p) - half_size + r;
	return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

void fragment() {
	// Metres keep the line weight consistent across the window and the smaller plates.
	vec2 h = extent * 0.5;
	vec2 p = (UV - 0.5) * extent;
	float d = rounded_box(p, h - 0.004, 0.025);
	float aa = max(fwidth(d), 0.0005);
	float near = 1.0 - smoothstep(0.04, 0.22, distance(cursor, p));
	vec2 end = smoothstep(vec2(0.0), vec2(0.012), abs(p) - h + vec2(arm));
	float corner = end.x * end.y;
	float width = mix(0.004, 0.011, corner * (0.38 + 0.62 * near));
	float stroke = 1.0 - smoothstep(width * 0.5, width * 0.5 + aa, abs(d + width * 0.5));
	float inside = 1.0 - smoothstep(-aa, 0.0, d);
	float fill = 0.11;
	if (plate) {
		vec2 grid = p * 54.0;
		float dot_mask = 1.0 - smoothstep(0.04, 0.14 + fwidth(grid.x), length(fract(grid) - 0.5));
		fill += 0.19 * dot_mask;
	} else {
		// The window remains opaque and receives clicks through the empty centre.
		fill *= smoothstep(-0.003, 0.0, rounded_box(p, h - 0.04, 0.023));
	}
	vec3 ice = mix(vec3(0.68, 0.84, 1.0), vec3(0.09, 0.76, 1.0), near);
	vec3 tint = mix(ice, vec3(1.0, 0.67, 0.055), held);
	float halo = exp(-abs(d) * 90.0) * (0.08 + near * 0.23);
	ALBEDO = mix(tint * 0.39, tint, stroke);
	ALPHA = focus * max(stroke, inside * (fill + halo)) * REAL_VISIBILITY;
}
