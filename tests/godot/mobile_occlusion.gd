extends SceneTree

# This test needs a real Mobile framebuffer. The dummy headless renderer
# cannot reproduce the two-bit alpha quantization of RGB10_A2.
func _initialize():
	create_timer(15).timeout.connect(func(): quit(1))
	run.call_deferred()

func run():
	root.add_child(load("res://main.tscn").instantiate())
	var camera := root.get_camera_3d()
	var projection := camera.get_camera_projection()
	var pixel := Vector2i(camera.unproject_position(Vector3(0.34, 0.15, -1.55)))
	var layer := Image.create(32, 32, false, Image.FORMAT_RF)
	var depth := Texture2DArray.new()
	depth.create_from_images([layer, layer])
	RenderingServer.global_shader_parameter_set("META_ENVIRONMENT_DEPTH_TEXTURE", depth)
	RenderingServer.global_shader_parameter_set("META_ENVIRONMENT_DEPTH_PROJECTION_VIEW_LEFT", projection)
	RenderingServer.global_shader_parameter_set("META_ENVIRONMENT_DEPTH_AVAILABLE", true)
	root.transparent_bg = true
	camera.environment.background_mode = Environment.BG_CLEAR_COLOR

	# Sample the red panel at 1.55 m. Both endpoints, six intermediate
	# levels and a missing measurement must survive framebuffer conversion.
	var distances := [0.5, 1.358, 1.38, 1.40, 1.422, 1.443, 1.464, 3.0, 0.0]
	for index in distances.size():
		var d: float = distances[index]
		var clip := projection * Vector4(0, 0, -d, 1)
		layer.fill(Color(0.5 * (clip.z / clip.w + 1.0) if d > 0 else 0.0, 0, 0))
		depth.update_layer(layer, 0)
		for frame in 5:
			await RenderingServer.frame_post_draw
		var image := root.get_texture().get_image()
		var alpha := 0.0
		for x in 4:
			for y in 4:
				alpha += image.get_pixelv(pixel + Vector2i(x - 2, y - 2)).a / 16.0
		var expected := minf(index / 7.0, 1.0)
		if absf(alpha - expected) > 0.025:
			push_error("Depth %s m: expected alpha %s, got %s" % [d, expected, alpha])
			quit(1)
			return
	print("Mobile occlusion: six intermediate levels and fallback passed")
	quit()
