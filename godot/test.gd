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
	origin.scene_requested = true
	origin.set_process(true)
	layer.started = true
	await process_frame
	await process_frame
	var visible := root.transparent_bg and env.background_mode == Environment.BG_CLEAR_COLOR
	origin._scene_permission_result(origin.SCENE_PERMISSION, false)
	var denied: bool = root.transparent_bg and not depth.started
	origin._scene_permission_result(origin.SCENE_PERMISSION, true)
	var occluding: bool = depth.started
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
	WeatherService.forced_demo = "snow"
	var origin = load("res://main.tscn").instantiate()
	root.add_child(origin)
	var scene = origin.workspace
	await process_frame
	var background = await check_background(origin)
	var native_room = await check_native_room(origin)
	print("native room=", native_room)
	for app in ["counter", "color", "clock", "cube", "terrarium", "sky-window", "globe"]:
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
			and previous.surface_get_material(1).shader == preload("res://volume_clear.gdshader") \
			and previous.surface_get_material(1).render_priority > previous.surface_get_material(0).render_priority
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
	var snapping = check_snap(clock, counter)
	print("snapping=", snapping)
	var weather = await check_weather(origin, scene)
	print("weather=", weather)
	quit(0 if weather and native_room and snapping and counted and blue and lit and ticking and dragged and glow and placement
			and panels and plates and scaled_hit and background and aligned else 1)

# The weather apps draw the made-up snow, and a tap changes what they show.
func check_weather(origin, scene) -> bool:
	var service: WeatherService = origin.get_node("Weather")
	var answer := service.at_bytes(51.51, -0.13)
	var snow := answer.size() == 36 and answer[0] == 1 and answer[4] == WeatherService.CONDITIONS.find("snow")
	var here := service.here_bytes()
	var located := here[0] == 1 and is_equal_approx(here.decode_float(4), 35.7)
	var rounded := WeatherService.round_place(35.6812, 539.77) == Vector2(35.7, 179.8)
	var drawn := true
	for app in ["terrarium", "sky-window", "globe"]:
		var body = scene.get_node(app)
		drawn = drawn and body.display.mesh.get_surface_count() == 2 and body.shape.shape != null
	var terrarium = scene.get_node("terrarium")
	var before = terrarium.display.mesh
	await click(terrarium.global_position + Vector3.UP * 0.02)
	var tapped: bool = terrarium.display.mesh != before
	# The sky window changes city only from the buttons on its frame, not from the sky.
	var window = scene.get_node("sky-window")
	before = window.display.mesh
	await click(window.global_position)
	var kept: bool = window.display.mesh == before
	await click(window.to_global(Vector3(0.145, -0.134, 0.068)))
	var next: bool = window.display.mesh != before
	print("weather snow=", snow, " here=", located, " rounded=", rounded, " drawn=", drawn,
			" tapped=", tapped, " window kept=", kept, " next=", next)
	return snow and located and rounded and drawn and tapped and kept and next

func check_snap(clock, panel) -> bool:
	var polygon := PackedVector2Array([Vector2(-1,-1), Vector2(1,-1), Vector2(1,1), Vector2(-1,1)])
	var plate = clock.get_node("Handle")
	var table := {"label": "table", "polygon": polygon,
			"pose": Transform3D(Basis.IDENTITY, plate.global_position - Vector3.UP * 0.1)}
	var planes := [table]
	plate.room_planes = func(): return planes
	plate._move(clock, clock.global_position)
	if not plate.guide.visible or clock.support != clock.Support.FLOATING:
		return false
	plate._finish_move()
	if clock.support != clock.Support.RESTING or not is_equal_approx(plate.global_position.y, table.pose.origin.y + 0.01):
		return false
	planes.clear()
	var before: Vector3 = clock.global_position
	plate._move(clock, before + Vector3(0.1, 0.01, 0))
	if not clock.global_position.is_equal_approx(before + Vector3.RIGHT * 0.1):
		return false
	plate._move(clock, before + Vector3.UP * 0.2)
	if clock.support != clock.Support.FLOATING:
		return false
	var wall := {"label": "wall", "polygon": polygon,
			"pose": Transform3D(Basis(Vector3.RIGHT, PI / 2), panel.global_position - Vector3.BACK * 0.1)}
	planes.append(wall)
	var handle = panel.get_node("Handle")
	handle.room_planes = func(): return planes
	handle._move(panel, wall.pose.origin + Vector3(1.1, 0, 0.1))
	if handle.guide.visible:
		return false
	handle._move(panel, wall.pose.origin + Vector3.BACK * 0.1)
	handle._finish_move()
	if not panel.global_position.is_equal_approx(wall.pose.origin + Vector3.BACK * 0.01):
		return false
	plate._move(clock, wall.pose.origin + Vector3.BACK * (plate.extent.y / 2 + 0.1))
	plate._finish_move()
	return clock.support == clock.Support.MOUNTED and clock.global_basis.z.normalized().is_equal_approx(Vector3.BACK)

class SceneManager:
	var queries := 0

	func are_scene_anchors_created():
		return queries > 0

	func create_scene_anchors():
		queries += 1
		return OK

class SceneEntity:
	const COMPONENT_TYPE_BOUNDED_2D = 3
	const COMPONENT_TYPE_BOUNDED_3D = 4
	var table := false

	func get_semantic_labels():
		return ["table" if table else "wall_face"]

	func is_component_enabled(component):
		return component == (COMPONENT_TYPE_BOUNDED_3D if table else COMPONENT_TYPE_BOUNDED_2D)

	func get_boundary_2d():
		return PackedVector2Array([Vector2(0, 0), Vector2(2, 0), Vector2(2, 1), Vector2(0, 1)])

	func get_bounding_box_3d():
		return AABB(Vector3(-1, -0.5, -0.8), Vector3(2, 1, 0.8))

func check_native_room(origin) -> bool:
	var manager := SceneManager.new()
	origin.scene_manager = manager
	origin.depth_provider = null
	origin.scene_allowed = false
	origin._set_room_visible(true)
	var ok := manager.queries == 0
	origin._scene_permission_result(origin.SCENE_PERMISSION, true)
	origin._set_room_visible(false)
	origin._set_room_visible(true)
	ok = ok and manager.queries == 1
	var tracker := XRPositionalTracker.new()
	tracker.type = XRServer.TRACKER_ANCHOR
	tracker.name = &"test_room"
	XRServer.add_tracker(tracker)
	var anchor := XRAnchor3D.new()
	anchor.tracker = tracker.name
	origin.add_child(anchor)
	var entity := SceneEntity.new()
	var surface = preload("res://room_surface.tscn").instantiate()
	anchor.add_child(surface)
	surface.setup_scene(entity)
	ok = ok and origin.room_planes().is_empty()
	tracker.set_pose(&"default", Transform3D.IDENTITY, Vector3.ZERO, Vector3.ZERO, XRPose.XR_TRACKING_CONFIDENCE_HIGH)
	await process_frame
	var planes = origin.room_planes()
	ok = ok and planes.size() == 1 and planes[0].label == "wall" \
			and planes[0].pose.basis.y.is_equal_approx(Vector3.BACK) \
			and Geometry2D.is_point_in_polygon(Vector2(1, -0.5), planes[0].polygon)
	surface.free()
	entity.table = true
	surface = preload("res://room_surface.tscn").instantiate()
	anchor.add_child(surface)
	surface.setup_scene(entity)
	var pose := Transform3D(Basis(Vector3.RIGHT, -PI / 2), Vector3(0, 0.8, -1))
	tracker.set_pose(&"default", pose, Vector3.ZERO, Vector3.ZERO, XRPose.XR_TRACKING_CONFIDENCE_HIGH)
	await process_frame
	planes = origin.room_planes()
	ok = ok and planes.size() == 1 and planes[0].label == "table" \
			and planes[0].pose.basis.y.is_equal_approx(Vector3.UP) \
			and planes[0].pose.origin.is_equal_approx(pose.origin)
	origin._set_room_visible(false)
	ok = ok and origin.room_planes().is_empty()
	anchor.free()
	XRServer.remove_tracker(tracker)
	origin.scene_manager = null
	return ok
