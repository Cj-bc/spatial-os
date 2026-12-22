// A volume's colours arrive as the guest's sRGB bytes in CUSTOM0, so the host never
// converts them one by one in GDScript. The Compatibility renderer draws in sRGB;
// the others want linear colour.
uniform bool linear_output = true;

vec4 guest_color(vec4 srgb) {
	if (!linear_output) return srgb;
	vec3 c = srgb.rgb;
	vec3 lo = c / 12.92;
	vec3 hi = pow((c + 0.055) / 1.055, vec3(2.4));
	return vec4(mix(hi, lo, lessThan(c, vec3(0.04045))), srgb.a);
}
