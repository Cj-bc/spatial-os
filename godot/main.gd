extends XROrigin3D

const App = preload("res://app.gd")
const Handle = preload("res://handle.gd")
const SideInput = preload("res://input.gd")
var mouse: XRController3D
var workspace := Node3D.new()

func _ready():
	add_child(workspace)
	var xr := XRServer.find_interface("OpenXR")
	if xr and xr.is_initialized():
		get_viewport().use_xr = true
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_DISABLED)
		_controller("left", 1)
		_controller("right", 2)
		# Floor-based runtimes report eye height only after tracking starts.
		xr.session_visible.connect(_place_workspace, CONNECT_ONE_SHOT)
	else:
		mouse = SideInput.make_controller(self, "right_hand", "aim", 2)
		var pointer = mouse.get_node("Pointer")
		pointer.active_button_action = "trigger_click"
		pointer.show_laser = XRToolsFunctionPointer.LaserShow.HIDE
		pointer.enabled = true
		pointer.visible = true
	var layout := {
		"counter": Vector3(-0.34, 0.12, -1.55),
		"color": Vector3(0.34, 0.12, -1.55),
		"clock": Vector3(-0.32, -0.39, -1.40),
		"cube": Vector3(0.32, -0.42, -1.44),
	}
	for app in layout:
		var body := App.new()
		body.name = app
		workspace.add_child(body)
		body.position = layout[app]
		body.rotation.y = atan2(-body.position.x, -body.position.z)
		if not body.start(app):
			push_error("Could not initialize " + app)
			body.queue_free()
		else:
			var handle := Handle.new()
			handle.name = "Handle"
			body.add_child(handle)
	print("Spatial OS: OpenXR=%s, apps=%s" % [get_viewport().use_xr, workspace.get_child_count()])

func _place_workspace():
	workspace.position = $Camera.position
	workspace.rotation.y = $Camera.rotation.y
	print("Spatial OS: workspace placed")

func _controller(side: String, id: int):
	var input := SideInput.new()
	add_child(input)
	input.setup(self, side, id)
	input.touch.button_pressed.connect(func(button):
		if button == "ax_button":
			_place_workspace()
	)

func _input(event):
	if not mouse:
		return
	# Simulate the aim pose and trigger only. XR Tools owns picking on both paths.
	if event is InputEventMouseMotion:
		mouse.look_at(mouse.global_position + $Camera.project_ray_normal(event.position))
	if event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			mouse.button_pressed.emit("trigger_click")
		else:
			mouse.button_released.emit("trigger_click")
