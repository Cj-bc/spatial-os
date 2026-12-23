extends RefCounted

# Trusted registry. Owns every surface's pixels and every volume's meshes and
# enforces quotas. A method that refuses returns the reason as a String, which
# the guest bindings turn into a trap. Otherwise it returns an ID or null.

const MAX_DIMENSION := 1024
const MAX_SURFACES_PER_OWNER := 4
const MAX_SURFACES := 16
## Metres along each side of a volume's box.
const MAX_VOLUME_SIZE := 2.0
## Metres along each side of a volume's box as the compositor draws it, scale included.
const MAX_PLACED_SIZE := 4.0
const MAX_VOLUMES_PER_OWNER := 2
const MAX_VOLUMES := 8
const MAX_VERTICES := 65536
const MAX_TRIANGLES := 65536
## The compositor hit-tests every collider each frame, so colliders stay coarse.
const MAX_COLLIDER_TRIANGLES := 256
## A volume's meshes may reach this far past its box, to forgive rounding.
const BOX_SLACK := 1e-4

class Surface:
	var id: int
	var owner: int
	var width: int
	var height: int
	var pixels: PackedByteArray
	## Bumped on every accepted update so a renderer can tell what to upload.
	var version := 0

class Volume:
	var id: int
	var owner: int
	## Full extent of the box along x, y and z, centered on the volume's origin.
	var size: Vector3
	var positions := PackedFloat32Array()
	var normals := PackedFloat32Array()
	var colors := PackedByteArray()
	var indices := PackedInt32Array()
	var collider_positions := PackedFloat32Array()
	var collider_indices := PackedInt32Array()
	## Bumped on every accepted mesh update so a renderer can tell what to upload.
	var version := 0

var _surfaces := {}
var _volumes := {}
# One counter for surfaces and volumes, so an ID names at most one of them.
var _next_id := 1
var _next_owner := 1

## Owner IDs are never reused within a session.
func new_owner() -> int:
	_next_owner += 1
	return _next_owner - 1

func create(owner: int, width: int, height: int):
	if width < 1 or height < 1 or width > MAX_DIMENSION or height > MAX_DIMENSION:
		return "surface size %dx%d is outside 1..%d" % [width, height, MAX_DIMENSION]
	if _surfaces.size() >= MAX_SURFACES:
		return "too many surfaces"
	if owned_by(owner).size() >= MAX_SURFACES_PER_OWNER:
		return "too many surfaces for this component"
	var s := Surface.new()
	s.id = _take_id()
	s.owner = owner
	s.width = width
	s.height = height
	s.pixels.resize(width * height * 4)
	_surfaces[s.id] = s
	return s.id

func update(owner: int, id: int, rgba: PackedByteArray):
	var s := get_surface(id)
	if not s or s.owner != owner:
		return "surface not owned by this component"
	var expected := s.width * s.height * 4
	if rgba.size() != expected:
		return "update must be exactly %d bytes, got %d" % [expected, rgba.size()]
	s.pixels = rgba.duplicate()
	s.version += 1
	return null

func release(owner: int, id: int):
	var s := get_surface(id)
	if not s or s.owner != owner:
		return "surface not owned by this component"
	_surfaces.erase(id)
	return null

func release_owner(owner: int):
	for s in owned_by(owner):
		_surfaces.erase(s.id)
	for v in volumes_owned_by(owner):
		_volumes.erase(v.id)

func get_surface(id: int) -> Surface:
	return _surfaces.get(id)

func has_surface(id: int) -> bool:
	return _surfaces.has(id)

func surfaces() -> Array:
	return _surfaces.values()

func owned_by(owner: int) -> Array:
	return surfaces().filter(func(s): return s.owner == owner)

func create_volume(owner: int, size: Vector3):
	for side in [size.x, size.y, size.z]:
		# NaN fails this comparison too.
		if not (side > 0 and side <= MAX_VOLUME_SIZE):
			return "volume size must be within 0..%s m on every side" % MAX_VOLUME_SIZE
	if _volumes.size() >= MAX_VOLUMES:
		return "too many volumes"
	if volumes_owned_by(owner).size() >= MAX_VOLUMES_PER_OWNER:
		return "too many volumes for this component"
	var v := Volume.new()
	v.id = _take_id()
	v.owner = owner
	v.size = size
	_volumes[v.id] = v
	return v.id

func update_volume(owner: int, id: int, positions: PackedFloat32Array, normals: PackedFloat32Array,
		colors: PackedByteArray, indices: PackedInt32Array):
	var v := get_volume(id)
	if not v or v.owner != owner:
		return "volume not owned by this component"
	var problem = _check_triangles(v.size, positions, indices, MAX_TRIANGLES)
	if problem:
		return problem
	var vertices := positions.size() / 3
	if normals.size() != vertices * 3:
		return "a mesh needs one normal per vertex"
	for n in normals:
		if not is_finite(n):
			return "non-finite normal"
	if colors.size() != vertices * 4:
		return "a mesh needs one rgba color per vertex"
	v.positions = positions.duplicate()
	v.normals = normals.duplicate()
	v.colors = colors.duplicate()
	v.indices = indices.duplicate()
	v.version += 1
	return null

func set_collider(owner: int, id: int, positions: PackedFloat32Array, indices: PackedInt32Array):
	var v := get_volume(id)
	if not v or v.owner != owner:
		return "volume not owned by this component"
	var problem = _check_triangles(v.size, positions, indices, MAX_COLLIDER_TRIANGLES)
	if problem:
		return problem
	v.collider_positions = positions.duplicate()
	v.collider_indices = indices.duplicate()
	return null

func release_volume(owner: int, id: int):
	var v := get_volume(id)
	if not v or v.owner != owner:
		return "volume not owned by this component"
	_volumes.erase(id)
	return null

func get_volume(id: int) -> Volume:
	return _volumes.get(id)

func has_volume(id: int) -> bool:
	return _volumes.has(id)

func volumes() -> Array:
	return _volumes.values()

func volumes_owned_by(owner: int) -> Array:
	return volumes().filter(func(v): return v.owner == owner)

func _take_id() -> int:
	_next_id += 1
	return _next_id - 1

# Whole vertices and triangles, every vertex finite and inside the box, every
# index naming a vertex. Returns the reason for refusing, or null.
func _check_triangles(size: Vector3, positions: PackedFloat32Array, indices: PackedInt32Array, max_triangles: int):
	if positions.size() % 3 != 0:
		return "positions must be x, y, z per vertex"
	if indices.size() % 3 != 0:
		return "indices must be three per triangle"
	var vertices := positions.size() / 3
	if vertices > MAX_VERTICES:
		return "too many vertices"
	if indices.size() / 3 > max_triangles:
		return "too many triangles"
	var half := size / 2 + Vector3.ONE * BOX_SLACK
	for i in positions.size():
		# NaN fails this comparison too.
		if not (absf(positions[i]) <= half[i % 3]):
			return "vertex outside the volume's box"
	for i in indices:
		# Indices arrive as u32; past 2^31 they read as negative here.
		if i < 0 or i >= vertices:
			return "index past the last vertex"
	return null
