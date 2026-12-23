extends Node3D

# Draws what the compositor placed, in its reference space, which is this
# node's: panels with the apps' pixels, volumes with their meshes, the
# decorations it asks for, and a ray and dot per cursor. Nothing here hit-tests
# or moves anything; the compositor decides it all each frame.

const SpatialCompositor = preload("res://compositor.gd")
## Decoration colours by kind, as the TypeScript renderer draws them.
const TINTS := [
	Color(0.86, 0.88, 0.93), # handle: light, so a thin line reads against any room
	Color(1.0, 0.85, 0.2), # handle-active
	Color(0.3, 0.8, 1.0), # snap-guide
	Color(0.13, 0.14, 0.18), # backdrop
	Color(0.93, 0.94, 0.97), # indicator
	Color(0.42, 0.45, 0.52), # indicator-dim
]
const RAY := Color("99cfff50")
const RAY_ON := Color("71e8ffbb")
const DOT := Color("e2fbff")
const DOT_OFF := Color(0.5, 0.5, 0.6)

var registry
## Nodes by surface or volume ID, with the version they last drew.
var panels := {}
var volumes := {}
var decorations: Array[MeshInstance3D] = []
var cursors: Array[Node3D] = []

func draw(frame: Dictionary):
	var drawn := {}
	for entry in frame.quads:
		drawn[entry.surface.id] = true
		_panel(entry.surface, entry.quad)
	for entry in frame.volumes:
		drawn[entry.volume.id] = true
		_volume(entry.volume, entry.placement)
	for nodes in [panels, volumes]:
		for id in nodes.keys():
			if not drawn.has(id):
				nodes[id].queue_free()
				nodes.erase(id)
	for i in frame.decorations.size():
		_decoration(i, frame.decorations[i])
	for i in range(frame.decorations.size(), decorations.size()):
		decorations[i].hide()
	for i in frame.cursors.size():
		_cursor(i, frame.cursors[i])
	for i in range(frame.cursors.size(), cursors.size()):
		cursors[i].hide()

## The panel drawing a surface, if it is on screen.
func panel_of(surface_id: int) -> MeshInstance3D:
	return panels.get(surface_id)

func volume_of(volume_id: int) -> MeshInstance3D:
	return volumes.get(volume_id)

static func _place(q: Quaternion, center: Vector3, scale_by := 1.0) -> Transform3D:
	return Transform3D(Basis(q.normalized()).scaled(Vector3.ONE * scale_by), center)

func _panel(surface, quad: Dictionary):
	var node: MeshInstance3D = panels.get(surface.id)
	if not node:
		node = MeshInstance3D.new()
		node.mesh = QuadMesh.new()
		node.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
		var material := ShaderMaterial.new()
		material.shader = preload("res://panel.gdshader")
		node.material_override = material
		node.set_meta("version", -1)
		add_child(node)
		panels[surface.id] = node
	node.transform = _place(quad.orientation, quad.center)
	node.mesh.size = Vector2(quad.width, quad.height)
	node.material_override.set_shader_parameter("size", Vector2(quad.width, quad.height))
	if node.get_meta("version") != surface.version:
		node.set_meta("version", surface.version)
		var image := Image.create_from_data(surface.width, surface.height, false, Image.FORMAT_RGBA8, surface.pixels)
		var texture: ImageTexture = node.material_override.get_shader_parameter("pixels")
		if texture and texture.get_size() == Vector2(image.get_size()):
			texture.update(image)
		else:
			node.material_override.set_shader_parameter("pixels", ImageTexture.create_from_image(image))

func _volume(volume, placement: Dictionary):
	var node: MeshInstance3D = volumes.get(volume.id)
	if not node:
		node = MeshInstance3D.new()
		node.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
		node.set_meta("version", -1)
		add_child(node)
		volumes[volume.id] = node
	node.transform = _place(placement.orientation, placement.center, placement.scale)
	if node.get_meta("version") != volume.version:
		node.set_meta("version", volume.version)
		node.mesh = _mesh(volume)

func _decoration(i: int, d: Dictionary):
	if i == decorations.size():
		var node := MeshInstance3D.new()
		node.mesh = QuadMesh.new()
		node.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
		var material := ShaderMaterial.new()
		material.shader = preload("res://decoration.gdshader")
		# Drawn in the compositor's order, after the panels they frame.
		material.render_priority = mini(i + 1, 100)
		node.material_override = material
		add_child(node)
		decorations.append(node)
	var node := decorations[i]
	node.transform = _place(d.orientation, d.center)
	node.mesh.size = Vector2(d.width, d.height)
	var material: ShaderMaterial = node.material_override
	material.set_shader_parameter("size", Vector2(d.width, d.height))
	material.set_shader_parameter("tint", TINTS[d.kind])
	material.set_shader_parameter("opacity", d.opacity)
	material.set_shader_parameter("style", d.style)
	node.show()

func _cursor(i: int, c: Dictionary):
	if i == cursors.size():
		var cursor := Node3D.new()
		var beam := MeshInstance3D.new()
		beam.name = "Beam"
		var box := BoxMesh.new()
		box.size = Vector3(0.002, 0.002, 1)
		beam.mesh = box
		beam.material_override = _light()
		cursor.add_child(beam)
		var dot := MeshInstance3D.new()
		dot.name = "Dot"
		var sphere := SphereMesh.new()
		sphere.radius = 0.007
		sphere.height = 0.014
		dot.mesh = sphere
		dot.material_override = _light()
		cursor.add_child(dot)
		add_child(cursor)
		cursors.append(cursor)
	var node := cursors[i]
	var beam: MeshInstance3D = node.get_node("Beam")
	var dot: MeshInstance3D = node.get_node("Dot")
	var origin: Vector3 = c.ray.origin
	var length := origin.distance_to(c.end)
	if length > 0.001:
		var along: Vector3 = (c.end - origin) / length
		var up := Vector3.UP if absf(along.y) < 0.99 else Vector3.BACK
		beam.transform = Transform3D(Basis.looking_at(along, up).scaled(Vector3(1, 1, length)), (origin + c.end) / 2)
		beam.show()
	else:
		beam.hide()
	beam.material_override.set_shader_parameter("tint", RAY_ON if c.hit else RAY)
	dot.position = c.end
	dot.material_override.set_shader_parameter("tint", DOT if c.hit else DOT_OFF)
	node.show()

static func _light() -> ShaderMaterial:
	var material := ShaderMaterial.new()
	material.shader = preload("res://translucent.gdshader")
	material.render_priority = 120
	return material

static func _vertices(values: PackedFloat32Array) -> PackedVector3Array:
	var result := PackedVector3Array()
	result.resize(values.size() / 3)
	for i in result.size():
		result[i] = Vector3(values[3 * i], values[3 * i + 1], values[3 * i + 2])
	return result

static func _mesh(volume) -> ArrayMesh:
	if volume.indices.is_empty():
		return null
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = _vertices(volume.positions)
	# Zero normals mark unlit geometry and cannot be normalized by ArrayMesh.
	var normals := _vertices(volume.normals)
	if normals[0] != Vector3.ZERO:
		arrays[Mesh.ARRAY_NORMAL] = normals
	var rgba: PackedByteArray = volume.colors
	var colors := PackedColorArray()
	var srgb := RenderingServer.get_current_rendering_method() == "gl_compatibility"
	for j in range(0, rgba.size(), 4):
		var color := Color8(rgba[j], rgba[j + 1], rgba[j + 2], rgba[j + 3])
		colors.append(color if srgb else color.srgb_to_linear())
	arrays[Mesh.ARRAY_COLOR] = colors
	# The guest uses counterclockwise triangles; Godot faces clockwise. Opaque
	# triangles write depth before the see-through ones are blended over them,
	# each kept in the guest's order.
	var opaque := PackedInt32Array()
	var blended := PackedInt32Array()
	var indices: PackedInt32Array = volume.indices
	for j in range(0, indices.size(), 3):
		var a := indices[j + 2]
		var b := indices[j + 1]
		var c := indices[j]
		var batch := opaque if colors[a].a == 1 and colors[b].a == 1 and colors[c].a == 1 else blended
		batch.append_array([a, b, c])
	var mesh := ArrayMesh.new()
	var solid := ShaderMaterial.new()
	solid.shader = preload("res://volume.gdshader")
	var glow := ShaderMaterial.new()
	glow.shader = preload("res://translucent.gdshader")
	# Godot sorts both fading surfaces as transparent. Draw the glow last.
	glow.render_priority = 1
	for batch in [[opaque, solid], [blended, glow]]:
		if batch[0].is_empty():
			continue
		arrays[Mesh.ARRAY_INDEX] = batch[0]
		mesh.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays)
		mesh.surface_set_material(mesh.get_surface_count() - 1, batch[1])
	return mesh
