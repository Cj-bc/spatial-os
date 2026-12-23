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
	create_timer(10).timeout.connect(func(): quit(1))
	run.call_deferred()

func frames(n := 2):
	for i in n:
		await process_frame

func aim(point: Vector3):
	var motion := InputEventMouseMotion.new()
	motion.position = root.get_camera_3d().unproject_position(point)
	root.push_input(motion, true)
	await frames()

func click(point: Vector3, end := Vector3.ZERO):
	await aim(point)
	for down in [true, false]:
		var button := InputEventMouseButton.new()
		button.position = root.get_camera_3d().unproject_position(point if down or end == Vector3.ZERO else end)
		button.button_index = MOUSE_BUTTON_LEFT
		button.pressed = down
		root.push_input(button, true)
		await frames()
		if down and end != Vector3.ZERO:
			await aim(end)

func surface(origin, app: String):
	for a in origin.host.apps():
		if a.name == app:
			var owned: Array = origin.host.registry.owned_by(a.owner)
			return owned[0] if owned else origin.host.registry.volumes_owned_by(a.owner)[0]

## The point on an app's panel at one of its pixels.
func pixel(origin, app: String, at: Vector2) -> Vector3:
	var s = surface(origin, app)
	var panel: MeshInstance3D = origin.stage.panel_of(s.id)
	var size: Vector2 = panel.mesh.size
	return panel.to_global(Vector3((at.x / s.width - 0.5) * size.x, (0.5 - at.y / s.height) * size.y, 0))

func run():
	var origin = load("res://main.tscn").instantiate()
	root.add_child(origin)
	await process_frame
	var background = await check_background(origin)
	var native_room = await check_native_room(origin)
	var stage = origin.stage
	var names = origin.host.apps().map(func(a): return a.name)
	var launched: bool = names == ["counter", "color", "clock", "cube"]
	var counter = surface(origin, "counter")
	var color = surface(origin, "color")
	var clock = surface(origin, "clock")
	var cube = surface(origin, "cube")
	var drawn: bool = launched and stage.panel_of(counter.id) and stage.panel_of(color.id) \
			and stage.volume_of(clock.id) and stage.volume_of(cube.id)
	# The compositor's cursor must end where the mouse points, as the rendering camera sees it.
	var camera := root.get_camera_3d()
	var aligned := camera.get_class() == "Camera3D"
	for at in [Vector2(4, 4), Vector2(252, 4)]:
		var edge := pixel(origin, "counter", at)
		await aim(edge)
		var dot: Node3D = stage.cursors[0].get_node("Dot")
		aligned = aligned and stage.cursors[0].visible and dot.global_position.distance_to(edge) < 0.002 \
				and camera.unproject_position(dot.global_position).distance_to(camera.unproject_position(edge)) < 1.0
	# The frame shows near the pointer, with the decoration shader.
	drawn = drawn and stage.decorations.any(func(d): return d.visible \
			and d.material_override.shader == preload("res://decoration.gdshader"))
	var before: PackedByteArray = counter.pixels
	await click(pixel(origin, "counter", Vector2(128, 192)))
	var counted: bool = surface(origin, "counter").pixels != before
	await click(pixel(origin, "color", Vector2(157, 212)))
	var i := (80 * 256 + 128) * 4
	var blue: bool = surface(origin, "color").pixels.slice(i, i + 4) == PackedByteArray([70, 120, 240, 255])
	var version: int = cube.version
	await click(stage.volume_of(cube.id).global_position)
	var lit: bool = surface(origin, "cube").version != version
	var mesh: ArrayMesh = stage.volume_of(clock.id).mesh
	var glow: bool = mesh.get_surface_count() == 2 \
			and mesh.surface_get_material(1).shader == preload("res://translucent.gdshader") \
			and mesh.surface_get_material(1).render_priority > 0
	version = clock.version
	await create_timer(1.1).timeout
	var ticking: bool = surface(origin, "clock").version != version
	# Drag the counter by the middle of its frame's top strip.
	var panel: MeshInstance3D = stage.panel_of(counter.id)
	var top: Vector3 = panel.to_global(Vector3.UP * (panel.mesh.size.y / 2 + 0.02))
	var start_y := panel.global_position.y
	await click(top, top + Vector3.UP * 0.2)
	var dragged := panel.global_position.y > start_y + 0.1
	var planes = check_planes(origin)
	print("counter=", counted, " blue=", blue, " cube=", lit, " clock=", ticking, " drag=", dragged)
	print("launched=", launched, " drawn=", drawn, " clock glow=", glow, " mouse alignment=", aligned)
	print("background=", background, " native room=", native_room, " planes=", planes)
	quit(0 if launched and drawn and aligned and counted and blue and lit and glow and ticking and dragged
			and background and native_room and planes else 1)

## Room surfaces reach the compositor in the workspace's space, with IDs that
## stay put while a surface is tracked and are not reused after it goes.
func check_planes(origin) -> bool:
	var polygon := PackedVector2Array([Vector2(-1, -1), Vector2(1, -1), Vector2(1, 1), Vector2(-1, 1)])
	var wall := {"label": "wall", "polygon": polygon, "key": "a",
			"pose": Transform3D(Basis(Vector3.RIGHT, PI / 2), Vector3(0, 1, -3))}
	var table := {"label": "table", "polygon": polygon, "key": "b",
			"pose": Transform3D(Basis.IDENTITY, Vector3(0, 0.8, -1))}
	var surfaces := [wall, table]
	origin.planes_source = func(): return surfaces
	var saved: Transform3D = origin.workspace.transform
	origin.workspace.transform = Transform3D(Basis(Vector3.UP, PI / 2), Vector3(0, 1, 0))
	var first: Array = origin._planes()
	surfaces.erase(wall)
	var second: Array = origin._planes()
	surfaces.append(wall)
	var third: Array = origin._planes()
	origin.workspace.transform = saved
	origin.planes_source = origin.room_planes
	# Turned a quarter about Y and raised 1 m, the wall 3 m ahead is 3 m to the workspace's right.
	return first.size() == 2 and first[0].center.is_equal_approx(Vector3(3, 0, 0)) \
			and first[0].kind == 0 and first[1].kind == 3 \
			and (first[0].orientation * Vector3.BACK).is_equal_approx(Vector3.LEFT) \
			and second.size() == 1 and second[0].id == first[1].id \
			and third[1].id != first[0].id and third[0].id == first[1].id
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
