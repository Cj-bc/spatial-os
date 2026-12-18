extends MultiMeshInstance3D

# WebXR provides joint locations and radii, but no vendor hand mesh. Draw
# the 24 bones as overlapping ellipsoids in a single draw call per hand.
const FIRST_JOINTS = [
	XRHandTracker.HAND_JOINT_THUMB_METACARPAL,
	XRHandTracker.HAND_JOINT_INDEX_FINGER_METACARPAL,
	XRHandTracker.HAND_JOINT_MIDDLE_FINGER_METACARPAL,
	XRHandTracker.HAND_JOINT_RING_FINGER_METACARPAL,
	XRHandTracker.HAND_JOINT_PINKY_FINGER_METACARPAL,
]

func _ready():
	hide()
	var sphere := SphereMesh.new()
	sphere.radius = 1.0
	sphere.height = 2.0
	sphere.radial_segments = 12
	sphere.rings = 6
	var material := ShaderMaterial.new()
	material.shader = preload("res://hand.gdshader")
	sphere.material = material
	multimesh = MultiMesh.new()
	multimesh.transform_format = MultiMesh.TRANSFORM_3D
	multimesh.mesh = sphere
	multimesh.instance_count = XRHandTracker.HAND_JOINT_MAX - 2
	cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF

func update_hand(tracker: XRHandTracker):
	var count := 0
	for joint in range(XRHandTracker.HAND_JOINT_THUMB_METACARPAL, XRHandTracker.HAND_JOINT_MAX):
		var parent := XRHandTracker.HAND_JOINT_WRIST if joint in FIRST_JOINTS else joint - 1
		var a := tracker.get_hand_joint_transform(parent).origin
		var b := tracker.get_hand_joint_transform(joint).origin
		if not a.is_finite() or not b.is_finite() or a.is_equal_approx(b):
			continue
		var radius := clampf(tracker.get_hand_joint_radius(joint), 0.004, 0.016)
		var axes := Basis(Quaternion(Vector3.BACK, a.direction_to(b)))
		var size := Vector3(radius, radius, a.distance_to(b) * 0.5 + radius)
		multimesh.set_instance_transform(count, Transform3D(axes.scaled_local(size), (a + b) * 0.5))
		count += 1
	multimesh.visible_instance_count = count
	show()
