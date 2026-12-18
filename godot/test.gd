extends SceneTree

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

func run():
	var origin = load("res://main.tscn").instantiate()
	root.add_child(origin)
	var scene = origin.workspace
	await process_frame
	for app in ["counter", "color", "clock", "cube"]:
		if not scene.has_node(app):
			push_error("Missing " + app)
			quit(1)
			return
	var counter = scene.get_node("counter")
	var color = scene.get_node("color")
	var cube = scene.get_node("cube")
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
	var start = counter.to_global(Vector3.UP * 0.28)
	var original_y = counter.position.y
	await click(start, start + Vector3.UP * 0.2)
	var dragged = counter.position.y > original_y + 0.1
	print("counter=", counted, " blue=", blue, " cube=", lit, " clock=", ticking, " drag=", dragged)
	print("clock glow=", glow, " support=", placement)
	quit(0 if counted and blue and lit and ticking and dragged and glow and placement else 1)
