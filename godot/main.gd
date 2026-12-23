extends XROrigin3D

# The scene around the host. The workspace node is the compositor's reference
# space: every frame the controllers, hands and mouse become rays there, the
# room's surfaces become planes, and the stage draws what the compositor returns.

const SideInput = preload("res://input.gd")
const Host = preload("res://host.gd")
const Stage = preload("res://stage.gd")
const InputQueue = preload("res://input_queue.gd")
const Room = preload("res://room.gd")
## The bundled apps and the world each is launched for.
const BUNDLED := {"counter": "app", "color": "app", "clock": "timed-volume-app", "cube": "volume-app"}
## The desktop mouse's pointer ID. XR sides use 1 and 2.
const MOUSE := 3
var host := Host.new()
var input := InputQueue.new()
var stage := Stage.new()
## Milliseconds on a clock that never goes back. Tests replace it.
var now_ms: Callable = func() -> float: return Time.get_ticks_msec()
## The room's surfaces this frame. Tests replace it.
var planes_source: Callable = room_planes
## Where the mouse is over the window, or null when it is not.
var mouse_at = null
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
# Plane IDs stay the same while the backend tracks the same surface, and are
# not reused.
var _plane_ids := {}
var _next_plane_id := 1

func _ready():
	set_process(false)
	add_child(workspace)
	stage.name = "Stage"
	workspace.add_child(stage)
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
		if OS.has_feature("web"):
			add_child(preload("res://webxr.gd").new())
	host.fault.connect(func(who, problem): push_warning("Spatial OS: %s stopped: %s" % [who, problem]))
	var refused = host.use_compositor("compositor", FileAccess.get_file_as_bytes("res://apps/compositor.wasm"))
	if refused:
		push_error("Could not start " + refused)
	for app in BUNDLED:
		var owner = host.launch(app, FileAccess.get_file_as_bytes("res://apps/%s.wasm" % app), BUNDLED[app])
		if owner is String:
			push_error("Could not launch " + owner)
	_frame()
	for app in host.apps():
		var drawn: Array = host.registry.owned_by(app.owner) + host.registry.volumes_owned_by(app.owner)
		if drawn.any(func(r): return r.version > 0):
			print("Spatial OS: %s ready" % app.name)
	print("Spatial OS: OpenXR=%s, apps=%s" % [get_viewport().use_xr, host.apps().size()])
	get_tree().process_frame.connect(_frame)

# The start of every frame: input, then the host's frame, then drawing it.
func _frame():
	var now: float = now_ms.call()
	input.expire(now)
	for side in get_tree().get_nodes_in_group("spatial_inputs"):
		side.poll(input, now, reference_ray)
	if mouse_at != null and desktop_camera and not get_viewport().use_xr:
		input.sample(MOUSE, _mouse_ray(mouse_at))
	stage.draw(host.frame(input.drain(), _planes(), {"time": now}))

## A pose's -Z as a ray in the compositor's reference space.
func reference_ray(pose: Transform3D) -> Dictionary:
	var local := workspace.global_transform.affine_inverse() * pose
	return {"origin": local.origin, "direction": (-local.basis.z).normalized()}

func _mouse_ray(at: Vector2) -> Dictionary:
	var to_reference := workspace.global_transform.affine_inverse()
	return {"origin": to_reference * desktop_camera.project_ray_origin(at),
			"direction": (to_reference.basis * desktop_camera.project_ray_normal(at)).normalized()}

func _planes() -> Array:
	var to_reference := workspace.global_transform.affine_inverse()
	var planes := []
	var seen := {}
	for surface in planes_source.call():
		var key = surface.get("key", planes.size())
		if not _plane_ids.has(key):
			_plane_ids[key] = _next_plane_id
			_next_plane_id += 1
		seen[key] = true
		planes.append(Room.plane(_plane_ids[key], to_reference * surface.pose, surface.polygon, surface.label))
	for key in _plane_ids.keys():
		if not seen.has(key):
			_plane_ids.erase(key)
	return planes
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
	if not desktop_camera or get_viewport().use_xr:
		return
	if event is InputEventMouseMotion or event is InputEventMouseButton:
		mouse_at = event.position
	if event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT:
		if event.pressed:
			input.down(MOUSE, _mouse_ray(event.position))
		else:
			input.up(MOUSE, _mouse_ray(event.position))

func _notification(what):
	if what == NOTIFICATION_WM_MOUSE_EXIT:
		mouse_at = null
		input.remove(MOUSE)

# Tracked surfaces in global coordinates, each with a key that stays the same
# while it is tracked. Plane polygons use local X/Z.
func room_planes() -> Array:
	var result := []
	if scene_manager and scene_allowed and get_viewport().transparent_bg:
		for surface in get_tree().get_nodes_in_group("room_surfaces"):
			var anchor := surface.get_parent() as XRAnchor3D
			if anchor and anchor.get_has_tracking_data():
				result.append(surface.plane().merged({"key": surface.get_instance_id()}))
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
		match Room.surface_kind(pose.basis.y, label):
			Room.SurfaceKind.WALL:
				walls += 1
			Room.SurfaceKind.LEVEL:
				levels += 1
			_:
				continue
		web_planes.append({"pose": pose, "polygon": polygon, "label": label, "key": "web%d" % i})
	if room_source.planeIssue:
		return "WebXR planes: " + str(room_source.planeIssue) + " | " + features
	return "WebXR planes: walls=%d, level=%d | %s" % [walls, levels, features]
