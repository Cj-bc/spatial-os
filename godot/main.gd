extends XROrigin3D

const App = preload("res://app.gd")
const Handle = preload("res://handle.gd")
const SideInput = preload("res://input.gd")
var mouse: XRController3D
var desktop_camera: Camera3D
var workspace := Node3D.new()
var passthrough
var passthrough_available := true
const SCENE_PERMISSION := "com.oculus.permission.USE_SCENE"
var depth_provider
var scene_requested := false
var scene_allowed := false
var scene_manager
var room_source
var web_planes := []

func _ready():
	set_process(false)
	add_child(workspace)
	var xr := XRServer.find_interface("OpenXR")
	if xr and xr.is_initialized():
		get_viewport().use_xr = true
		if OS.has_feature("android"):
			_start_passthrough(xr)
		DisplayServer.window_set_vsync_mode(DisplayServer.VSYNC_DISABLED)
		_controller("left", 1)
		_controller("right", 2)
		# Floor-based runtimes report eye height only after tracking starts.
		xr.session_visible.connect(_place_workspace, CONNECT_ONE_SHOT)
	else:
		# With no head tracker XRCamera3D skips projection updates. A regular
		# camera keeps rendering and mouse rays on the same projection.
		desktop_camera = Camera3D.new()
		desktop_camera.environment = $Camera.environment
		add_child(desktop_camera)
		desktop_camera.make_current()
		# The WebXR right-hand tracker can appear while the page is open.
		mouse = SideInput.make_controller(self, "mouse", "aim", 2)
		var pointer = mouse.get_node("Pointer")
		pointer.active_button_action = "trigger_click"
		pointer.show_laser = XRToolsFunctionPointer.LaserShow.HIDE
		pointer.enabled = true
		pointer.visible = true
		if OS.has_feature("web"):
			add_child(preload("res://webxr.gd").new())
	var layout := {
		"counter": Vector3(-0.34, 0.12, -1.55),
		"color": Vector3(0.34, 0.12, -1.55),
		"clock": Vector3(-0.32, -0.39, -1.40),
		"cube": Vector3(0.32, -0.42, -1.44),
		"sky-window": Vector3(-0.92, 0.0, -1.30),
		"globe": Vector3(0.92, -0.08, -1.30),
		"terrarium": Vector3(0.0, -0.80, -1.25),
	}
	var weather := WeatherService.new()
	weather.name = "Weather"
	add_child(weather)
	for app in layout:
		var body := App.new()
		body.name = app
		body.weather = weather
		workspace.add_child(body)
		body.position = layout[app]
		body.rotation.y = atan2(-body.position.x, -body.position.z)
		if not body.start(app):
			push_error("Could not initialize " + app)
			body.queue_free()
		else:
			var handle := Handle.new()
			handle.name = "Handle"
			handle.room_planes = room_planes
			body.add_child(handle)
	print("Spatial OS: OpenXR=%s, apps=%s" % [get_viewport().use_xr, workspace.get_child_count()])

func _start_passthrough(xr: XRInterface):
	# The Quest compositor supplies the room behind the projection layer.
	# Keep the desktop project loadable without the Android vendor addon.
	if not Engine.has_singleton("OpenXRFbPassthroughExtension") or \
			not XRInterface.XR_ENV_BLEND_MODE_ALPHA_BLEND in xr.get_supported_environment_blend_modes():
		print("Spatial OS: passthrough unavailable, keeping VR sky")
		return
	passthrough = Engine.get_singleton("OpenXRFbPassthroughExtension")
	passthrough.openxr_fb_passthrough_state_changed.connect(_passthrough_changed)
	if Engine.has_singleton("OpenXRMetaEnvironmentDepthExtension"):
		depth_provider = Engine.get_singleton("OpenXRMetaEnvironmentDepthExtension")
	if ClassDB.can_instantiate("OpenXRFbSceneManager"):
		scene_manager = ClassDB.instantiate("OpenXRFbSceneManager")
		scene_manager.auto_create = false
		var surface := preload("res://room_surface.tscn")
		for label in ["wall_face", "floor", "table"]:
			scene_manager.set("scenes/" + label, surface)
		add_child(scene_manager)
	if depth_provider or scene_manager:
		get_tree().on_request_permissions_result.connect(_scene_permission_result)
		xr.session_stopping.connect(_set_room_visible.bind(false))
	xr.environment_blend_mode = XRInterface.XR_ENV_BLEND_MODE_ALPHA_BLEND
	set_process(true)

func _passthrough_changed(event: int):
	passthrough_available = event == passthrough.PASSTHROUGH_ERROR_RESTORED

func _process(_delta):
	# The extension starts asynchronously on the render thread and can restart
	# after sleep. Show the sky until the full-room layer is actually running.
	var running: bool = passthrough_available and passthrough.is_passthrough_started() \
			and passthrough.get_current_layer_purpose() == passthrough.LAYER_PURPOSE_RECONSTRUCTION
	if get_viewport().transparent_bg != running:
		_set_room_visible(running)

func _set_room_visible(enabled: bool):
	$Camera.environment.background_mode = Environment.BG_CLEAR_COLOR if enabled else Environment.BG_SKY
	get_viewport().transparent_bg = enabled
	print("Spatial OS: passthrough visible=", enabled)
	if not enabled:
		_stop_depth()
	elif scene_manager or (depth_provider and depth_provider.is_environment_depth_supported()):
		# Ask only once, after passthrough is running. Permission dialogs can
		# interrupt the session, so a restart must not trigger another prompt.
		if not scene_requested:
			scene_requested = true
			scene_allowed = OS.request_permission(SCENE_PERMISSION)
		_start_room_services()

func _scene_permission_result(permission: String, granted: bool):
	if permission != SCENE_PERMISSION:
		return
	scene_allowed = granted
	if granted:
		_start_room_services()
	else:
		_stop_depth()

func _start_room_services():
	if not scene_allowed or not get_viewport().transparent_bg:
		return
	if scene_manager and not scene_manager.are_scene_anchors_created():
		if scene_manager.create_scene_anchors() != OK:
			push_warning("Could not query Quest room anchors")
	# The material shaders sample the provider directly. A depth node would
	# reject the boundary pixels before their fractional opacity can blend.
	if depth_provider and depth_provider.is_environment_depth_supported():
		if not depth_provider.is_environment_depth_started():
			depth_provider.start_environment_depth()
		print("Spatial OS: environment depth=", depth_provider.is_environment_depth_started())

func _stop_depth():
	if depth_provider and depth_provider.is_environment_depth_started():
		depth_provider.stop_environment_depth()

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

func _unhandled_input(event):
	if not mouse or get_viewport().use_xr:
		return
	# Simulate the aim pose and trigger only. XR Tools owns picking on both paths.
	if event is InputEventMouseMotion or event is InputEventMouseButton:
		var origin := desktop_camera.project_ray_origin(event.position)
		mouse.look_at_from_position(origin, origin + desktop_camera.project_ray_normal(event.position))
	if event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			mouse.button_pressed.emit("trigger_click")
		else:
			mouse.button_released.emit("trigger_click")

# Only collect tracked surfaces during a move. Plane polygons use local X/Z.
func room_planes() -> Array:
	var result := []
	if scene_manager and scene_allowed and get_viewport().transparent_bg:
		for surface in get_tree().get_nodes_in_group("room_surfaces"):
			var anchor := surface.get_parent() as XRAnchor3D
			if anchor and anchor.get_has_tracking_data():
				result.append(surface.plane())
	result.append_array(web_planes)
	return result

func refresh_web_planes() -> String:
	web_planes.clear()
	var features: String = room_source.roomStatus()
	var planes = room_source.planes()
	if planes == null:
		return "WebXR planes: waiting for tracking | " + features
	var walls := 0
	var levels := 0
	for i in int(planes.length):
		var p = planes[i]
		var m = p.matrix
		var pose := Transform3D(Vector3(m[0], m[1], m[2]), Vector3(m[4], m[5], m[6]),
				Vector3(m[8], m[9], m[10]), Vector3(m[12], m[13], m[14]))
		pose = global_transform * XRServer.get_reference_frame() * pose
		var polygon := PackedVector2Array()
		var points = p.polygon
		for j in int(points.length):
			var point = points[j]
			polygon.append(Vector2(point.x, point.z))
		var label: String = p.label
		match Handle.surface_kind(pose.basis.y, label):
			Handle.SurfaceKind.WALL:
				walls += 1
			Handle.SurfaceKind.LEVEL:
				levels += 1
			_:
				continue
		web_planes.append({"pose": pose, "polygon": polygon, "label": label})
	if room_source.planeIssue:
		return "WebXR planes: " + str(room_source.planeIssue) + " | " + features
	return "WebXR planes: walls=%d, level=%d | %s" % [walls, levels, features]
