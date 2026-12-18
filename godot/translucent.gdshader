shader_type spatial;
render_mode unshaded, shadows_disabled, depth_draw_never;
#include "occlusion.gdshaderinc"

uniform vec4 tint : source_color = vec4(1.0);

void fragment() {
	ALBEDO = COLOR.rgb * tint.rgb;
	ALPHA = COLOR.a * tint.a * REAL_VISIBILITY;
}
