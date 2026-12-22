extends SceneTree

# Drive a real XRController3D and XR Tools pointer with the same tracker
# interface exposed by OpenXR Vendors, without requiring a headset in CI.
func _initialize():
	create_timer(8).timeout.connect(func(): quit(1))
	run.call_deferred()

func settle():
	for i in 5:
		await physics_frame
	await process_frame

func point(tracker: XRControllerTracker, at: Vector3, valid := true):
	tracker.set_pose("default", Transform3D.IDENTITY.looking_at(at), Vector3.ZERO, Vector3.ZERO,
			XRPose.XR_TRACKING_CONFIDENCE_LOW if valid else XRPose.XR_TRACKING_CONFIDENCE_NONE)

func run():
	var scene = load("res://main.tscn").instantiate()
	root.add_child(scene)
	await process_frame
	var input = load("res://input.gd").new()
	scene.add_child(input)
	var tracker := XRControllerTracker.new()
	var wrist := XRHandTracker.new()
	wrist.name = "/user/hand_tracker/left"
	wrist.has_tracking_data = true
	wrist.hand_tracking_source = XRHandTracker.HAND_TRACKING_SOURCE_UNOBSTRUCTED
	input.wrist_tracker = wrist.name
	XRServer.add_tracker(wrist)
	tracker.name = "/user/fbhandaim/left"
	XRServer.add_tracker(tracker)
	input.hand = input.make_controller(scene, tracker.name, "default", 1)
	var counter = scene.workspace.get_node("counter")
	var button = counter.to_global(Vector3(0, -0.13, 0))
	point(tracker, button)
	await settle()
	var initial = counter.image.get_data()
	tracker.set_input("index_pinch", true)
	await settle()
	var pressed = initial != counter.image.get_data()
	point(tracker, button, false)
	await settle()
	var cancelled = initial == counter.image.get_data() and counter.presses.is_empty()
	point(tracker, button)
	await settle()
	var disarmed = counter.presses.is_empty()
	tracker.set_input("index_pinch", false)
	await settle()
	tracker.set_input("index_pinch", true)
	await settle()
	tracker.set_input("index_pinch", false)
	await settle()
	var clicked = initial != counter.image.get_data()
	var clock = scene.workspace.get_node("clock")
	var plate = clock.get_node("Handle")
	var start = plate.global_position
	point(tracker, start)
	await settle()
	var hover = plate.focus > 0
	tracker.set_input("index_pinch", true)
	await settle()
	point(tracker, start + Vector3.LEFT * 0.2)
	await settle()
	var moved = plate.global_position.x < start.x - 0.1
	tracker.set_input("system_gesture", true)
	await settle()
	var released = plate.held_by == null and input.active == null
	var touch := XRControllerTracker.new()
	touch.name = "left_hand"
	touch.profile = "/interaction_profiles/oculus/touch_controller"
	XRServer.add_tracker(touch)
	input.touch = input.make_controller(scene, touch.name, "aim", 1)
	# Keep the hand aim valid while the controller becomes active.
	tracker.set_input("system_gesture", false)
	tracker.set_input("index_pinch", false)
	touch.set_pose("aim", Transform3D.IDENTITY.looking_at(scene.workspace.get_node("color").position),
			Vector3.ZERO, Vector3.ZERO, XRPose.XR_TRACKING_CONFIDENCE_HIGH)
	await settle()
	var ray = input.touch.get_node("Pointer")
	var aimed = ray.last_target == scene.workspace.get_node("color")
	touch.set_pose("aim", Transform3D.IDENTITY.looking_at(button), Vector3.ZERO, Vector3.ZERO,
			XRPose.XR_TRACKING_CONFIDENCE_HIGH)
	await settle()
	var switched = input.active == input.touch and not input.hand.get_node("Pointer").enabled \
			and aimed and ray.last_target == counter
	var before_trigger = counter.image.get_data()
	touch.set_input("trigger_click", true)
	await settle()
	touch.set_input("trigger_click", false)
	await settle()
	var trigger = before_trigger != counter.image.get_data()
	touch.profile = "none"
	await settle()
	var returned = input.active == input.hand and not ray.enabled
	wrist.has_tracking_data = false
	await settle()
	var lost = input.active == null
	print("pressed=", pressed, " cancelled=", cancelled, " disarmed=", disarmed, " clicked=", clicked,
			" hover=", hover, " moved=", moved, " released=", released,
			" switched=", switched, " trigger=", trigger, " returned=", returned, " lost=", lost)
	XRServer.remove_tracker(wrist)
	XRServer.remove_tracker(touch)
	XRServer.remove_tracker(tracker)
	quit(0 if pressed and cancelled and disarmed and clicked and hover and moved and released
			and switched and trigger and returned and lost else 1)
