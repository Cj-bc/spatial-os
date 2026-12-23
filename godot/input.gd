extends Node

# One side's pointer: the Touch controller when it is in hand, otherwise the
# tracked hand's aim and pinch. Each frame `poll` gives the input queue its ray
# and its press. Losing tracking holds a press for the queue's grace period, so
# a hand that drops out of view for a moment keeps what it holds.

var touch: XRController3D
var hand: XRController3D
var wrist_tracker: StringName
## The pointer ID this side's events carry, whichever source is active.
var id: int
var active: XRController3D
# A newly active source must be released once before it can press, so picking
# up a controller with the trigger held does not click.
var armed := false
var initial_aim := Vector3.ZERO
## WebXR reports select as events on a live source rather than as buttons.
var web := false
var web_live := false
var web_down := false

func setup(origin: XROrigin3D, side: String, pointer: int):
	id = pointer
	add_to_group("spatial_inputs")
	touch = make_controller(origin, side + "_hand", "aim")
	if OS.has_feature("android") and ClassDB.class_exists("OpenXRFbHandTrackingMesh"):
		wrist_tracker = "/user/hand_tracker/" + side
		# FB hand aim gives a pointing pose, even though its name is "default".
		hand = make_controller(origin, "/user/fbhandaim/" + side, "default")
		_add_hand_mesh(origin, side)

static func make_controller(origin: XROrigin3D, tracker: String, pose: String) -> XRController3D:
	var controller := XRController3D.new()
	controller.tracker = tracker
	controller.pose = pose
	origin.add_child(controller)
	return controller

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

## Gives `queue` this side's ray and press for the frame. `reference` turns a
## global pose into a ray in the compositor's reference space.
func poll(queue, now_ms: float, reference: Callable):
	var next: XRController3D
	var down := false
	if web:
		if web_live:
			next = touch
			down = web_down
	# FB hand aim can outlive the hand during a handover. Prefer a live
	# controller even if the previous hand aim is still marked valid.
	elif _touch_active():
		next = touch
		down = touch.is_button_pressed("trigger_click")
	elif _hand_active():
		if hand.is_button_pressed("system_gesture") or hand.is_button_pressed("menu_gesture"):
			# The hand is opening the system menu, not pointing: end any press now.
			if active:
				print("Spatial OS: active pointer none")
			active = null
			queue.remove(id)
			return
		next = hand
		down = hand.is_button_pressed("index_pinch")
	if active != next:
		active = next
		armed = false
		initial_aim = Vector3.ZERO
		print("Spatial OS: active pointer ", active.tracker if active else "none")
		if active and OS.is_debug_build() and active == touch:
			initial_aim = -active.global_basis.z
	if not active:
		queue.lose(id, now_ms)
		return
	# Diagnose a stuck beam on device without logging any pose coordinates.
	if initial_aim != Vector3.ZERO and initial_aim.dot(-active.global_basis.z) < 0.985:
		print("Spatial OS: controller aim moved ", active.tracker)
		initial_aim = Vector3.ZERO
	var ray: Dictionary = reference.call(active.global_transform)
	queue.sample(id, ray)
	if not down:
		armed = true
	if down and armed and not queue.is_pressed(id):
		queue.down(id, ray)
	elif not down and queue.is_pressed(id):
		queue.up(id, ray)
