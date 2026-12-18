extends Node3D

# Godot 4.8's WebXR adapter rotates each joint to the humanoid bone axes.
# The generic-hand skin expects WebXR axes, so undo that self-inverse rotation.
const WEBXR_AXES = Basis(Vector3.LEFT, Vector3.FORWARD, Vector3.DOWN)
var skeleton: Skeleton3D
var bones := PackedInt32Array()

func _init(side: String):
	hide()
	# Only the Web export packages these meshes. Keep native imports independent.
	var model: Node3D = load("res://web_hands/%s.glb" % side).instantiate()
	add_child(model)
	skeleton = model.get_node("Armature/Skeleton3D")
	var mesh := skeleton.get_child(0) as MeshInstance3D
	var material := ShaderMaterial.new()
	material.shader = preload("res://hand.gdshader")
	mesh.material_override = material
	mesh.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF

	# Left and right use different bone orders. Resolve by name once, in
	# XRHandTracker order starting at the wrist (WebXR has no palm joint).
	bones.append(skeleton.find_bone("wrist"))
	for finger in ["thumb", "index-finger", "middle-finger", "ring-finger", "pinky-finger"]:
		for segment in ["metacarpal", "phalanx-proximal", "phalanx-intermediate", "phalanx-distal", "tip"]:
			if finger == "thumb" and segment == "phalanx-intermediate":
				continue
			bones.append(skeleton.find_bone(finger + "-" + segment))
	assert(not bones.has(-1) and bones.size() == XRHandTracker.HAND_JOINT_MAX - 1)

func update_hand(tracker: XRHandTracker):
	# The skin has 25 independent root bones in reference-space coordinates.
	for i in bones.size():
		var pose := tracker.get_hand_joint_transform(XRHandTracker.HAND_JOINT_WRIST + i)
		pose.basis *= WEBXR_AXES
		skeleton.set_bone_pose(bones[i], pose)
	show()
