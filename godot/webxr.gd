extends CanvasLayer

# The browser owns session lifetime. Keep the desktop camera and the four
# guests alive so leaving immersive mode preserves edits and panel positions.
var xr
var origin
var bar := VBoxContainer.new()
var buttons := HBoxContainer.new()
var status := Label.new()
var require_room := false
var sides := []
var hands := []
var place_pending := false
var depth_texture: Texture2DArray
var depth_bridge
var depth_handle := 0
var plane_delay := 0.0
var plane_status := ""

func _ready():
	origin = get_parent()
	set_process(false)
	xr = XRServer.find_interface("WebXR")
	if not xr:
		return
	add_child(bar)
	bar.position = Vector2(16, 16)
	buttons.add_theme_constant_override("separation", 10)
	bar.add_child(buttons)
	bar.add_child(status)
	xr.session_supported.connect(_supported)
	xr.session_started.connect(_started)
	xr.session_failed.connect(_failed)
	xr.session_ended.connect(_ended)
	xr.selectstart.connect(_select.bind(true))
	xr.selectend.connect(_select.bind(false))
	for mode in ["immersive-vr", "immersive-ar"]:
		xr.is_session_supported(mode)

func _supported(mode: String, supported: bool):
	if not supported:
		return
	_add_mode("Enter VR" if mode == "immersive-vr" else "Enter AR", mode)
	if mode == "immersive-ar":
		_add_mode("AR (planes only)", mode, true)

func _add_mode(title: String, mode: String, planes_only := false):
	var button := Button.new()
	button.text = title
	button.custom_minimum_size = Vector2(124, 48)
	button.pressed.connect(_enter.bind(mode, planes_only))
	buttons.add_child(button)

func _enter(mode: String, planes_only := false):
	# initialize must run directly in the user gesture on WebXR.
	bar.hide()
	xr.session_mode = mode
	xr.required_features = "local"
	# The original TypeScript host uses viewer-height local space without meshes.
	xr.optional_features = "hand-tracking" if planes_only else "local-floor,hand-tracking"
	require_room = mode == "immersive-ar" and not planes_only
	if require_room:
		xr.required_features += ",plane-detection,mesh-detection"
	else:
		xr.optional_features += ",plane-detection"
	if mode == "immersive-ar":
		xr.optional_features += ",depth-sensing"
		if not depth_texture:
			var blank := Image.create(1, 1, false, Image.FORMAT_R8)
			depth_texture = Texture2DArray.new()
			depth_texture.create_from_images([blank, blank])
			depth_handle = RenderingServer.texture_get_native_handle(depth_texture.get_rid())
			RenderingServer.global_shader_parameter_set("web_depth_texture", depth_texture)
	xr.requested_reference_space_types = "local" if planes_only else "local-floor, local"
	if not xr.initialize():
		_failed("WebXR unavailable")

func _failed(message: String):
	push_warning(message)
	if require_room:
		status.text = "AR failed with plane + mesh required. Check permissions or try AR (planes only)."
	else:
		status.text = "WebXR could not start. Try again."
	bar.show()

func _started():
	origin.room_source = JavaScriptBridge.get_interface("SpatialDepth")
	plane_delay = 0.0
	plane_status = ""
	if xr.session_mode == "immersive-ar":
		depth_bridge = origin.room_source
	var pointer = origin.mouse.get_node("Pointer")
	origin.mouse.button_released.emit("trigger_click")
	pointer.enabled = false
	pointer.visible = false
	origin.get_node("Camera").make_current()
	get_viewport().use_xr = true
	origin._set_room_visible(xr.session_mode == "immersive-ar")
	# Godot reserves input sources 0 and 1 for left and right tracked rays.
	# Both hand pinches and controller triggers emit WebXR select events.
	for side in ["left", "right"]:
		var input := preload("res://input.gd").new()
		origin.add_child(input)
		input.setup(origin, side, sides.size() + 1)
		# WebXR has no OpenXR interaction profile. Feed the same capture
		# state machine from the browser's live input sources instead.
		input.set_process(false)
		sides.append(input)
		input.wrist_tracker = "/user/hand_tracker/" + side
		var hand := preload("res://web_hand.gd").new(side)
		origin.add_child(hand)
		hands.append(hand)
	place_pending = true
	set_process(true)
	print("Spatial OS: WebXR started ", xr.session_mode)

func _set_depth(views):
	var missing := Vector3(0, 0, -1)
	RenderingServer.global_shader_parameter_set("web_depth_left", Vector3(views[0], views[1], views[2]) if views else missing)
	RenderingServer.global_shader_parameter_set("web_depth_right", Vector3(views[3], views[4], views[5]) if views else missing)
	RenderingServer.global_shader_parameter_set("web_depth_flip", views != null and views[6] != 0)

func _process(delta):
	# Inspect every XR frame. Only transfer polygons on count changes or at 5 Hz.
	plane_delay -= delta
	if origin.room_source and (origin.room_source.sampleRoom() or plane_delay <= 0):
		plane_delay = 0.2
		var summary: String = origin.refresh_web_planes()
		if summary != plane_status:
			plane_status = summary
			print("Spatial OS: ", summary)
	if depth_bridge:
		_set_depth(depth_bridge.update(depth_handle))
	if place_pending:
		var head := XRServer.get_tracker("head") as XRPositionalTracker
		var pose := head.get_pose("default") if head else null
		if pose and pose.has_tracking_data:
			origin._place_workspace()
			place_pending = false
	for id in sides.size():
		var input = sides[id]
		var live: bool = xr.is_input_source_active(id) and input.touch.get_has_tracking_data()
		var tracker := XRServer.get_tracker(input.wrist_tracker) as XRHandTracker
		var tracked: bool = live and tracker != null and tracker.has_tracking_data
		if tracked != hands[id].visible:
			# A hand and controller can swap without a single inactive frame.
			# Cancel any previous grab before reusing that side's pointer.
			input.update_source(null, false)
			print("Spatial OS: hand joints ", input.touch.tracker, " ", tracked)
		if tracked:
			hands[id].update_hand(tracker)
		else:
			hands[id].hide()
		if live:
			if not input.active:
				input.update_source(input.touch, false)
		else:
			input.update_source(null, false)

func _select(id: int, down: bool):
	if id >= 0 and id < sides.size() and sides[id].active:
		sides[id].update_source(sides[id].touch, down)

func _ended():
	set_process(false)
	depth_bridge = null
	origin.room_source = null
	origin.web_planes.clear()
	_set_depth(null)
	for input in sides:
		input.update_source(null, false)
		input.touch.queue_free()
		input.queue_free()
	sides.clear()
	for hand in hands:
		hand.queue_free()
	hands.clear()
	get_viewport().use_xr = false
	# Godot 4.8 can leave the stereo framebuffer attached until the next
	# resize. Restore the canvas dimensions before the first mono draw.
	var size := get_window().size
	RenderingServer.viewport_set_size(get_viewport().get_viewport_rid(), size.x, size.y)
	origin._set_room_visible(false)
	origin.desktop_camera.make_current()
	origin.workspace.transform = Transform3D.IDENTITY
	var pointer = origin.mouse.get_node("Pointer")
	pointer.enabled = true
	pointer.visible = true
	status.text = plane_status.replace(" | ", "\n")
	bar.show()
	print("Spatial OS: WebXR ended")
