shader_type spatial;
render_mode unshaded, shadows_disabled, depth_draw_always;
#include "occlusion.gdshaderinc"
uniform sampler2D pixels : source_color, filter_linear, repeat_disable;
// The panel's size in metres. Its corners are rounded as the decorations' are.
uniform vec2 size = vec2(1.0);

void fragment() {
	vec2 p = (UV - 0.5) * size;
	vec2 q = abs(p) - size * 0.5 + 0.025;
	if (length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - 0.025 > 0.0) {
		discard;
	}
	ALBEDO = texture(pixels, UV).rgb;
	ALPHA = REAL_VISIBILITY;
	if (ALPHA < 0.004) discard;
}
