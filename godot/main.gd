extends XROrigin3D

const App = preload("res://app.gd")
const Handle = preload("res://handle.gd")
const Pointer = preload("res://addons/godot-xr-tools/functions/function_pointer.tscn")
var mouse: XRController3D
var workspace := Node3D.new()

func _ready():
	add_child(workspace)
	var xr := XRServer.find_interface("OpenXR")
	if xr and xr.is_initialized():
		get_viewport().use_xr = true
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_DISABLED)
		_controller("left_hand")
		_controller("right_hand")
		# Floor-based runtimes report eye height only after tracking starts.
		xr.session_visible.connect(_place_workspace, CONNECT_ONE_SHOT)
	else:
		mouse = _controller("right_hand")
	var index := 0
	for app in ["counter", "color", "clock", "cube"]:
		var body := App.new()
		body.name = app
		workspace.add_child(body)
		body.position = Vector3((index - 1) * 0.62, 0, -1.65) if index < 3 else Vector3(0, -0.49, -1.45)
		if not body.start(app):
			push_error("Could not initialize " + app)
			body.queue_free()
		else:
			var handle := Handle.new()
			handle.name = "Handle"
			handle.position.y = body.volume_size.y / 2 + 0.05 if body.volume_size.y else 0.31
			body.add_child(handle)
		index += 1
	print("Spatial OS: OpenXR=%s, apps=%s" % [get_viewport().use_xr, workspace.get_child_count()])

func _place_workspace():
	workspace.position = $Camera.position
	workspace.rotation.y = $Camera.rotation.y
	print("Spatial OS: workspace placed")

func _controller(hand: String) -> XRController3D:
	var controller := XRController3D.new()
	controller.tracker = hand
	controller.pose = "aim"
	add_child(controller)
	# Recenter without resetting the guests when the headset was asleep at launch.
	controller.button_pressed.connect(func(button):
		if button == "ax_button":
			_place_workspace()
	)
	var pointer := Pointer.instantiate()
	pointer.y_offset = 0.0
	pointer.laser_length = XRToolsFunctionPointer.LaserLength.COLLIDE
	pointer.set_meta("pointer_id", 1 if hand == "left_hand" else 2)
	if not get_viewport().use_xr:
		pointer.show_laser = XRToolsFunctionPointer.LaserShow.HIDE
	controller.add_child(pointer)
	return controller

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
