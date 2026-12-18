extends SceneTree

class DepthProvider:
	var started := false

	func is_environment_depth_supported():
		return true

	func is_environment_depth_started():
		return started

	func start_environment_depth():
		assert(not started)
		started = true

	func stop_environment_depth():
		assert(started)
		started = false

class RoomLayer:
	const LAYER_PURPOSE_RECONSTRUCTION = 0
	const PASSTHROUGH_ERROR_RESTORED = 2
	var started := false

	func is_passthrough_started():
		return started

	func get_current_layer_purpose():
		return LAYER_PURPOSE_RECONSTRUCTION

func check_background(origin) -> bool:
	var env: Environment = origin.get_node("Camera").environment
	var layer := RoomLayer.new()
	var fallback := not root.transparent_bg and env.background_mode == Environment.BG_SKY
	origin.passthrough = layer
	var depth := DepthProvider.new()
	origin.depth_provider = depth
	origin.depth_node = Node3D.new()
	origin.depth_node.hide()
	origin.get_node("Camera").add_child(origin.depth_node)
	origin.set_process(true)
	layer.started = true
	await process_frame
	await process_frame
	var visible := root.transparent_bg and env.background_mode == Environment.BG_CLEAR_COLOR
	origin._scene_permission_result(origin.SCENE_PERMISSION, false)
	var denied: bool = root.transparent_bg and not depth.started and not origin.depth_node.visible
	origin._scene_permission_result(origin.SCENE_PERMISSION, true)
	var occluding: bool = depth.started and origin.depth_node.visible
	origin._passthrough_changed(1)
	await process_frame
	var interrupted := not root.transparent_bg and env.background_mode == Environment.BG_SKY and not depth.started
	origin._passthrough_changed(RoomLayer.PASSTHROUGH_ERROR_RESTORED)
	await process_frame
	var resumed := root.transparent_bg and env.background_mode == Environment.BG_CLEAR_COLOR and depth.started
	layer.started = false
	await process_frame
	origin.set_process(false)
	origin.passthrough = null
	return fallback and visible and denied and occluding and interrupted and resumed and not root.transparent_bg and not depth.started

func _initialize():
	create_timer(8).timeout.connect(func(): quit(1))
	run.call_deferred()

func aim(point: Vector3):
	var motion := InputEventMouseMotion.new()
	motion.position = root.get_camera_3d().unproject_position(point)
	root.push_input(motion, true)
	for i in 4:
		await physics_frame

func click(point: Vector3, end := Vector3.ZERO):
	await aim(point)
	for down in [true, false]:
		var button := InputEventMouseButton.new()
		button.position = root.get_camera_3d().unproject_position(point)
		button.button_index = MOUSE_BUTTON_LEFT
		button.pressed = down
		root.push_input(button, true)
		await process_frame
		if down and end != Vector3.ZERO:
			await aim(end)

func resize_corners(body) -> bool:
	var handle = body.get_node("Handle")
	var center: Vector3 = handle.global_position
	var ok := true
	for sx in [-1, 1]:
		for sy in [-1, 1]:
			var start_scale: float = body.scale.x
			var corner := Vector3(sx, sy, 0)
			for amount in [0.04, -0.04]:
				var half_size: Vector2 = handle.extent / 2 - Vector2.ONE * 0.018
				var start := Vector3(half_size.x, half_size.y, 0) * corner + Vector3.BACK * 0.006
				var before: float = body.scale.x
				await click(handle.to_global(start), handle.to_global(start + corner * amount))
				var changed: bool = (body.scale.x - before) * signf(amount) > 0.04
				if not changed or handle.global_position.distance_to(center) > 0.001:
					push_error("Resize failed for %s at %s by %s" % [body.name, corner, amount])
					ok = false
			ok = ok and absf(start_scale - body.scale.x) < 0.015
	return ok

func run():
	var origin = load("res://main.tscn").instantiate()
	root.add_child(origin)
	var scene = origin.workspace
	await process_frame
	var background = await check_background(origin)
	for app in ["counter", "color", "clock", "cube"]:
		if not scene.has_node(app):
			push_error("Missing " + app)
			quit(1)
			return
	var counter = scene.get_node("counter")
	var color = scene.get_node("color")
	var cube = scene.get_node("cube")
	# Check both edges against the rendering camera, not the inactive XR camera.
	var aligned := root.get_camera_3d().get_class() == "Camera3D"
	for panel in [counter, color]:
		var edge: Vector3 = panel.to_global(Vector3(signf(panel.position.x) * 0.22, 0.15, 0))
		await aim(edge)
		var pointer = origin.mouse.get_node("Pointer")
		var camera := root.get_camera_3d()
		aligned = aligned and pointer.last_target == panel and camera.unproject_position(
				pointer.last_collided_at).distance_to(camera.unproject_position(edge)) < 1.0
	print("mouse alignment=", aligned)
	var before = counter.image.get_data()
	await click(counter.position + Vector3(0, -0.13, 0))
	var counted = counter.image.get_data() != before
	await click(color.position + Vector3(0.06, -0.17, 0))
	var blue = color.image.get_pixel(32, 32) == Color8(70, 120, 240)
	var mesh = cube.display.mesh
	await click(cube.position)
	var lit = cube.display.mesh != mesh
	var clock = scene.get_node("clock")
	var previous = clock.display.mesh
	var floating = previous.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
	var glow = previous.get_surface_count() == 2 and clock.shape.shape == null \
			and previous.surface_get_material(1).transparency == BaseMaterial3D.TRANSPARENCY_ALPHA
	clock.set_support(clock.Support.RESTING)
	var resting = clock.display.mesh
	var shadow = resting.surface_get_array_index_len(1) > previous.surface_get_array_index_len(1)
	clock.set_support(clock.Support.RESTING)
	var unchanged = resting == clock.display.mesh
	clock.set_support(clock.Support.MOUNTED)
	var mounted = clock.display.mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
	clock.set_support(clock.Support.FLOATING)
	var placement = shadow and unchanged and mounted[0].z < floating[0].z
	previous = clock.display.mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX]
	await create_timer(1.1).timeout
	var ticking = clock.display.mesh.surface_get_arrays(0)[Mesh.ARRAY_VERTEX] != previous
	var panels = await resize_corners(counter)
	var plates = await resize_corners(clock)
	# The front corner of the cube's plate stays accessible beneath its collider.
	var cube_plate = cube.get_node("Handle")
	var pivot = cube_plate.global_position
	await click(cube_plate.to_global(Vector3(0.17, -0.17, 0.006)),
			cube_plate.to_global(Vector3(0.22, -0.22, 0.006)))
	var enlarged = cube.scale.x > 1.1 and cube_plate.global_position.distance_to(pivot) < 0.001
	mesh = cube.display.mesh
	await click(cube.position)
	var scaled_hit = enlarged and cube.display.mesh != mesh
	var start = counter.to_global(Vector3.UP * 0.28)
	var original_y = counter.position.y
	await click(start, start + Vector3.UP * 0.2)
	var dragged = counter.position.y > original_y + 0.1
	print("counter=", counted, " blue=", blue, " cube=", lit, " clock=", ticking, " drag=", dragged)
	print("clock glow=", glow, " support=", placement)
	print("panel corners=", panels, " plate corners=", plates, " scaled cube hit=", scaled_hit, " background=", background)
	quit(0 if counted and blue and lit and ticking and dragged and glow and placement
			and panels and plates and scaled_hit and background and aligned else 1)
