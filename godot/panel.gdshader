shader_type spatial;
render_mode unshaded, shadows_disabled, depth_draw_always;
#include "occlusion.gdshaderinc"
uniform sampler2D pixels : source_color, filter_linear, repeat_disable;

void fragment() {
	vec2 q = abs(UV - 0.5) - 0.455;
	float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - 0.045;
	if (d > 0.0) {
		discard;
	}
	vec3 app = texture(pixels, UV).rgb;
	float edge = smoothstep(-0.004, 0.0, d);
	ALBEDO = app + vec3(0.045, 0.095, 0.18) * edge;
	ALPHA = REAL_VISIBILITY;
	if (ALPHA < 0.004) discard;
}
