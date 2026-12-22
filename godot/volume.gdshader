shader_type spatial;
// Guests wind triangles counterclockwise seen from outside. Godot takes clockwise as the
// front, so cull the other side rather than reversing every index on the CPU.
render_mode unshaded, shadows_disabled, depth_draw_always, cull_front;
#include "occlusion.gdshaderinc"
#include "volume_color.gdshaderinc"

void vertex() {
	COLOR = guest_color(CUSTOM0);
}

void fragment() {
	ALBEDO = COLOR.rgb;
	ALPHA = REAL_VISIBILITY;
	if (ALPHA < 0.004) discard;
}
