extends SceneTree

# Drive one side's input with the same tracker interface OpenXR Vendors
# exposes, without a headset in CI, through the scene's queue and compositor.
func _initialize():
	create_timer(8).timeout.connect(func(): quit(1))
	run.call_deferred()

func settle():
	for i in 3:
		await process_frame

func point(tracker: XRControllerTracker, pose: String, at: Vector3, valid := true):
	tracker.set_pose(pose, Transform3D.IDENTITY.looking_at(at), Vector3.ZERO, Vector3.ZERO,
			XRPose.XR_TRACKING_CONFIDENCE_LOW if valid else XRPose.XR_TRACKING_CONFIDENCE_NONE)

func pixels(scene, app: String) -> PackedByteArray:
	for a in scene.host.apps():
		if a.name == app:
			return scene.host.registry.owned_by(a.owner)[0].pixels
	return PackedByteArray()

func pixel(scene, app: String, at: Vector2) -> Vector3:
	for a in scene.host.apps():
		if a.name == app:
			var s = scene.host.registry.owned_by(a.owner)[0]
			var panel: MeshInstance3D = scene.stage.panel_of(s.id)
			var size: Vector2 = panel.mesh.size
			return panel.to_global(Vector3((at.x / s.width - 0.5) * size.x, (0.5 - at.y / s.height) * size.y, 0))
	return Vector3.ZERO

func run():
	var scene = load("res://main.tscn").instantiate()
	root.add_child(scene)
	await process_frame
	var now := [10_000.0]
	scene.now_ms = func(): return now[0]
	var input = load("res://input.gd").new()
	scene.add_child(input)
	input.id = 1
	input.add_to_group("spatial_inputs")
	var tracker := XRControllerTracker.new()
	var wrist := XRHandTracker.new()
	wrist.name = "/user/hand_tracker/left"
	wrist.has_tracking_data = true
	wrist.hand_tracking_source = XRHandTracker.HAND_TRACKING_SOURCE_UNOBSTRUCTED
	input.wrist_tracker = wrist.name
	XRServer.add_tracker(wrist)
	tracker.name = "/user/fbhandaim/left"
	XRServer.add_tracker(tracker)
	input.hand = input.make_controller(scene, tracker.name, "default")
	var button := pixel(scene, "counter", Vector2(128, 192))
	point(tracker, "default", button)
	await settle()
	var initial := pixels(scene, "counter")
	tracker.set_input("index_pinch", true)
	await settle()
	var pressed: bool = initial != pixels(scene, "counter")
	# Tracking drops out for a moment: the press is held and released as a click.
	point(tracker, "default", button, false)
	await settle()
	now[0] += 1000
	await settle()
	var held: bool = scene.input.is_pressed(1) and initial != pixels(scene, "counter")
	point(tracker, "default", button)
	tracker.set_input("index_pinch", false)
	await settle()
	var clicked: bool = initial != pixels(scene, "counter") and not scene.input.is_pressed(1)
	# Out of view for longer than the grace period: the press is cancelled, no click.
	var counted := pixels(scene, "counter")
	tracker.set_input("index_pinch", true)
	await settle()
	point(tracker, "default", button, false)
	await settle()
	now[0] += scene.input.GRACE_MS
	await settle()
	var cancelled: bool = not scene.input.is_pressed(1) and counted == pixels(scene, "counter")
	# Back in view with the pinch still closed: it must open before it presses again.
	point(tracker, "default", button)
	await settle()
	var disarmed: bool = not scene.input.is_pressed(1)
	tracker.set_input("index_pinch", false)
	await settle()
	tracker.set_input("index_pinch", true)
	await settle()
	var rearmed: bool = scene.input.is_pressed(1)
	tracker.set_input("system_gesture", true)
	await settle()
	var released: bool = not scene.input.is_pressed(1) and input.active == null
	tracker.set_input("system_gesture", false)
	tracker.set_input("index_pinch", false)
	# A controller in hand takes over from the hand aim that is still valid.
	var touch := XRControllerTracker.new()
	touch.name = "left_hand"
	touch.profile = "/interaction_profiles/oculus/touch_controller"
	XRServer.add_tracker(touch)
	input.touch = input.make_controller(scene, touch.name, "aim")
	var swatch := pixel(scene, "color", Vector2(157, 212))
	touch.set_pose("aim", Transform3D.IDENTITY.looking_at(swatch), Vector3.ZERO, Vector3.ZERO,
			XRPose.XR_TRACKING_CONFIDENCE_HIGH)
	await settle()
	var switched: bool = input.active == input.touch
	var before_trigger := pixels(scene, "color")
	touch.set_input("trigger_click", true)
	await settle()
	touch.set_input("trigger_click", false)
	await settle()
	var trigger: bool = before_trigger != pixels(scene, "color")
	touch.profile = "none"
	await settle()
	var returned: bool = input.active == input.hand
	wrist.has_tracking_data = false
	await settle()
	var lost: bool = input.active == null
	print("pressed=", pressed, " held=", held, " clicked=", clicked, " cancelled=", cancelled,
			" disarmed=", disarmed, " rearmed=", rearmed, " released=", released,
			" switched=", switched, " trigger=", trigger, " returned=", returned, " lost=", lost)
	XRServer.remove_tracker(wrist)
	XRServer.remove_tracker(touch)
	XRServer.remove_tracker(tracker)
	quit(0 if pressed and held and clicked and cancelled and disarmed and rearmed and released
			and switched and trigger and returned and lost else 1)
