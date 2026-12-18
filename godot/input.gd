extends Node

const Pointer = preload("res://addons/godot-xr-tools/functions/function_pointer.tscn")
const SELECT = "spatial_select"

var touch: XRController3D
var hand: XRController3D
var wrist_tracker: StringName
var active: XRController3D
var pressed := false
var armed := false
var initial_aim := Vector3.ZERO

func setup(origin: XROrigin3D, side: String, id: int):
	touch = make_controller(origin, side + "_hand", "aim", id)
	if OS.has_feature("android") and ClassDB.class_exists("OpenXRFbHandTrackingMesh"):
		wrist_tracker = "/user/hand_tracker/" + side
		hand = make_controller(origin, "/user/fbhandaim/" + side, "default", id)
		_add_hand_mesh(origin, side)

static func make_controller(origin: XROrigin3D, tracker: String, pose: String, id: int) -> XRController3D:
	var controller := XRController3D.new()
	controller.tracker = tracker
	controller.pose = pose
	origin.add_child(controller)
	var pointer := Pointer.instantiate()
	pointer.name = "Pointer"
	# FB hand aim already gives a pointing pose, even though its name is "default".
	pointer.hand_offset_mode = XRTools.HandOffsetMode.HAND_OFFSET_AIM
	pointer.y_offset = 0.0
	pointer.laser_length = XRToolsFunctionPointer.LaserLength.COLLIDE
	pointer.distance = 3.5
	# XR Tools' exported slots accept only StandardMaterial3D. Override the
	# visual meshes so the beam and reticle can share the soft depth shader.
	var laser := _light(Color("99cfff50"))
	pointer.get_node("Laser").material_override = laser
	pointer.get_node("Target").material_override = _light(Color("e2fbff"))
	pointer.pointing_event.connect(func(event):
		if event.event_type == XRToolsPointerEvent.Type.ENTERED:
			laser.set_shader_parameter("tint", Color("71e8ffbb"))
		elif event.event_type == XRToolsPointerEvent.Type.EXITED:
			laser.set_shader_parameter("tint", Color("99cfff50"))
	)
	pointer.target_radius = 0.007
	pointer.show_target = true
	pointer.set_meta("pointer_id", id)
	pointer.add_to_group("spatial_pointers")
	pointer.enabled = false
	pointer.visible = false
	pointer.active_button_action = SELECT
	controller.add_child(pointer)
	return controller

static func _light(color: Color) -> ShaderMaterial:
	var material := ShaderMaterial.new()
	material.shader = preload("res://translucent.gdshader")
	material.set_shader_parameter("tint", color)
	material.render_priority = 2
	return material

func _add_hand_mesh(origin: XROrigin3D, side: String):
	var wrist := XRNode3D.new()
	wrist.tracker = wrist_tracker
	wrist.show_when_tracked = true
	origin.add_child(wrist)
	# Instantiate by name so the PC project still imports without the vendor addon.
	var mesh = ClassDB.instantiate("OpenXRFbHandTrackingMesh")
	mesh.hand = 0 if side == "left" else 1
	var material := ShaderMaterial.new()
	material.shader = preload("res://hand.gdshader")
	mesh.material = material
	wrist.add_child(mesh)
	var modifier := XRHandModifier3D.new()
	modifier.hand_tracker = wrist.tracker
	mesh.add_child(modifier)

func _tracked(controller: XRController3D) -> bool:
	if not controller or not controller.get_has_tracking_data():
		return false
	var pose := controller.get_pose()
	return pose != null and pose.tracking_confidence != XRPose.XR_TRACKING_CONFIDENCE_NONE \
			and pose.transform.is_finite() and not pose.transform.is_equal_approx(Transform3D.IDENTITY)

func _touch_active() -> bool:
	if not _tracked(touch):
		return false
	# OpenXR stops updating poses when a profile unbinds. A cached valid pose
	# alone must not keep a controller active after it has been put down.
	var tracker := XRServer.get_tracker(touch.tracker) as XRControllerTracker
	return tracker != null and tracker.profile.begins_with("/interaction_profiles/")

func _hand_active() -> bool:
	if not _tracked(hand):
		return false
	var wrist := XRServer.get_tracker(wrist_tracker) as XRHandTracker
	return wrist != null and wrist.has_tracking_data \
			and wrist.hand_tracking_source != XRHandTracker.HAND_TRACKING_SOURCE_CONTROLLER \
			and wrist.hand_tracking_source != XRHandTracker.HAND_TRACKING_SOURCE_NOT_TRACKED

func _process(_delta):
	var next: XRController3D
	# FB hand aim can outlive the hand during a handover. Prefer a live
	# controller even if the previous hand aim is still marked valid.
	if _touch_active():
		next = touch
	elif _hand_active():
		if not hand.is_button_pressed("system_gesture") and not hand.is_button_pressed("menu_gesture"):
			next = hand
	var down := next != null and next.is_button_pressed("index_pinch" if next == hand else "trigger_click")
	update_source(next, down)

func update_source(next: XRController3D, down: bool):
	# Keep one pointer per side. A lost pinch must cancel, never click the last hit.
	if active != next:
		if active:
			var old := active.get_node("Pointer") as XRToolsFunctionPointer
			if old.target:
				XRToolsPointerEvent.exited(old, old.target, old.last_collided_at)
			if pressed:
				active.button_released.emit(SELECT)
			old.enabled = false
			old.visible = false
		active = next
		initial_aim = Vector3.ZERO
		pressed = false
		armed = false
		if active:
			var pointer := active.get_node("Pointer") as XRToolsFunctionPointer
			pointer.visible = true
			pointer.enabled = true
			print("Spatial OS: active pointer ", active.tracker)
			if OS.is_debug_build() and active == touch:
				initial_aim = -active.global_basis.z
	if not active:
		return
	# Diagnose a stuck beam on device without logging any pose coordinates.
	if initial_aim != Vector3.ZERO and initial_aim.dot(-active.global_basis.z) < 0.985:
		print("Spatial OS: controller aim moved ", active.tracker)
		initial_aim = Vector3.ZERO
	if not down:
		armed = true
	if armed and down != pressed:
		pressed = down
		if down:
			active.button_pressed.emit(SELECT)
		else:
			active.button_released.emit(SELECT)
