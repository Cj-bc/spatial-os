// Filter visibility, not distance. Averaging a hand with a distant wall
// would invent a surface in the empty space between them.
#if CURRENT_RENDERER == RENDERER_COMPATIBILITY
global uniform highp sampler2DArray web_depth_texture : filter_nearest, repeat_disable;
global uniform vec3 web_depth_left;
global uniform vec3 web_depth_right;
global uniform bool web_depth_flip;
#define REAL_DEPTH web_depth_texture
#else
global uniform bool META_ENVIRONMENT_DEPTH_AVAILABLE;
global uniform highp sampler2DArray META_ENVIRONMENT_DEPTH_TEXTURE : filter_nearest, repeat_disable;
global uniform highp mat4 META_ENVIRONMENT_DEPTH_PROJECTION_VIEW_LEFT;
global uniform highp mat4 META_ENVIRONMENT_DEPTH_PROJECTION_VIEW_RIGHT;
#define REAL_DEPTH META_ENVIRONMENT_DEPTH_TEXTURE
#endif

float depth_tap(vec2 uv, vec3 projection, float distance_m, float fade) {
	float z = textureLod(REAL_DEPTH, vec3(uv, projection.z), 0.0).r;
	if (z <= 0.0 || z >= 1.0) return 1.0;
	float measured = projection.y / min(z * 2.0 - 1.0 + projection.x, -0.000001);
	float biased = measured * 1.03 + 0.02;
	return clamp(1.0 + (biased - distance_m) / fade, 0.0, 1.0);
}

// Mirrored pairs keep the footprint centered. Stagger both coordinates so
// a straight edge doesn't cross several samples at once and skip fade steps.
const vec2 OFFSETS[7] = {
	vec2(0.26, 0.04), vec2(-0.42, 0.24), vec2(0.10, -0.55),
	vec2(0.35, 0.66), vec2(-0.70, -0.16), vec2(0.84, -0.39), vec2(-0.53, 0.81)
};

// Mobile renders into RGB10_A2. Distribute the rounding error over a
// stationary 4x4 Bayer tile so the headset compositor sees six intermediate
// averages without temporal flicker. WebGL has enough alpha bits directly.
const float BAYER[16] = {
	0.0, 8.0, 2.0, 10.0,
	12.0, 4.0, 14.0, 6.0,
	3.0, 11.0, 1.0, 9.0,
	15.0, 7.0, 13.0, 5.0
};

float fade_level(float visibility, vec2 screen) {
	float level = floor(visibility * 7.0 + 0.5) / 7.0;
#if CURRENT_RENDERER == RENDERER_MOBILE
	ivec2 pixel = ivec2(mod(screen, 4.0));
	float threshold = (BAYER[pixel.y * 4 + pixel.x] + 0.5) / 16.0;
	return floor(level * 3.0 + threshold) / 3.0;
#else
	return level;
#endif
}

float visibility_at(vec3 position, mat4 camera, int eye, vec2 screen, vec2 viewport) {
	vec3 projection;
	vec2 uv;
	float distance_m;
#if CURRENT_RENDERER == RENDERER_COMPATIBILITY
	projection = eye == 0 ? web_depth_left : web_depth_right;
	if (projection.z < 0.0) return 1.0;
	uv = screen / viewport;
	if (web_depth_flip) uv.y = 1.0 - uv.y;
	distance_m = -position.z;
#else
	if (!META_ENVIRONMENT_DEPTH_AVAILABLE) return 1.0;
	mat4 pv = eye == 0 ? META_ENVIRONMENT_DEPTH_PROJECTION_VIEW_LEFT : META_ENVIRONMENT_DEPTH_PROJECTION_VIEW_RIGHT;
	vec4 clip = pv * camera * vec4(position, 1.0);
	if (clip.w <= 0.0) return 1.0;
	uv = clip.xy / clip.w * 0.5 + 0.5;
	if (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0)))) return 1.0;
	// In an OpenGL perspective matrix composed with a rigid view transform,
	// row Z is -A * row W plus (0,0,0,B). Recover A,B even for infinite far.
	vec4 rz = transpose(pv)[2];
	vec4 rw = transpose(pv)[3];
	float a = -dot(rz.xyz, rw.xyz);
	projection = vec3(a, rz.w + a * rw.w, float(eye));
	distance_m = clip.w;
#endif
	float fade = 0.06 + 0.06 * distance_m;
	vec2 radius = 18.0 / viewport;
	float sum = 0.0;
	for (int i = 0; i < 7; i++) {
		vec2 offset = OFFSETS[i] * radius;
		sum += depth_tap(uv + offset, projection, distance_m, fade);
		sum += depth_tap(uv - offset, projection, distance_m, fade);
	}
	// Seven intervals give six intermediate opacities plus hidden and visible.
	return fade_level(sum / 14.0, screen);
}

#define REAL_VISIBILITY visibility_at(VERTEX, INV_VIEW_MATRIX, int(VIEW_INDEX), FRAGCOORD.xy, VIEWPORT_SIZE)
