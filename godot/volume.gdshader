shader_type spatial;
render_mode unshaded, shadows_disabled, depth_draw_always;
#include "occlusion.gdshaderinc"

void fragment() {
	ALBEDO = COLOR.rgb;
	ALPHA = REAL_VISIBILITY;
	if (ALPHA < 0.004) discard;
}
