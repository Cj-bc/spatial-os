shader_type spatial;
render_mode unshaded, depth_prepass_alpha;
#include "occlusion.gdshaderinc"

void fragment() {
	float rim = pow(1.0 - abs(dot(NORMAL, VIEW)), 2.0);
	ALBEDO = mix(vec3(0.075, 0.21, 0.39), vec3(0.44, 0.95, 1.0), rim);
	ALPHA = (0.42 + 0.56 * rim) * REAL_VISIBILITY;
}
