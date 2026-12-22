shader_type spatial;
// The see-through triangles of a volume, drawn after its opaque ones. See volume.gdshader.
render_mode unshaded, shadows_disabled, depth_draw_never, cull_front;
#include "occlusion.gdshaderinc"
#include "volume_color.gdshaderinc"

void vertex() {
	COLOR = guest_color(CUSTOM0);
}

void fragment() {
	ALBEDO = COLOR.rgb;
	ALPHA = COLOR.a * REAL_VISIBILITY;
}
