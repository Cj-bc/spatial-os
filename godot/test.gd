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
	var previous = clock.image.get_data()
	await create_timer(1.1).timeout
	var ticking = clock.image.get_data() != previous
	var start = counter.get_node("Handle").global_position
	await click(start, start + Vector3.UP * 0.2)
	var dragged = counter.position.y > 0.1
	print("counter=", counted, " blue=", blue, " cube=", lit, " clock=", ticking, " drag=", dragged)
	quit(0 if counted and blue and lit and ticking and dragged else 1)
