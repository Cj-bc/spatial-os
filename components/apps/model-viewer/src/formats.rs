//! Reading model files the user opens: OBJ, STL (binary and ASCII), PLY (ASCII and
//! binary) and glTF 2.0 (`.glb`, or `.gltf` with its buffers embedded as data URIs).
//! Each reader turns a file into one `Model`. A glTF model's color texture (PNG or JPEG)
//! is looked up at each vertex, since the host draws a color per vertex; other textures,
//! and what a viewer cannot show, are left out.

use std::io::Cursor;

use crate::geom::{Model, V3, cross, dot, normalize};
use crate::obj;
use crate::texture::Image;

/// Color of a surface that names none.
const PLAIN: [u8; 4] = [200, 200, 205, 255];

/// The file extensions `open` reads.
pub const EXTENSIONS: [&str; 5] = ["obj", "stl", "ply", "glb", "gltf"];

/// A model read from a file, and whether it looks right with flat shading, as a model
/// made of flat faces with no normals of its own does.
pub struct Opened {
    pub model: Model,
    pub flat: bool,
}

/// Reads a model file. The format comes from the extension of `name`, or failing that
/// from the first bytes.
pub fn open(name: &str, bytes: &[u8]) -> Result<Opened, String> {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let format = match ext.as_str() {
        "obj" | "stl" | "ply" | "glb" | "gltf" => ext.as_str(),
        _ => sniff(bytes),
    };
    let opened = match format {
        "stl" => Opened {
            model: stl(bytes)?,
            flat: true,
        },
        "ply" => ply(bytes)?,
        "glb" | "gltf" => Opened {
            model: gltf(bytes)?,
            flat: false,
        },
        _ => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| "not a model file this app reads".to_string())?;
            let has_normals = text.lines().any(|l| l.trim_start().starts_with("vn "));
            Opened {
                model: obj::parse(text)?,
                flat: !has_normals,
            }
        }
    };
    if opened.model.triangles() == 0 {
        return Err("the file has no triangles".into());
    }
    Ok(opened)
}

/// Guesses the format from the first bytes.
fn sniff(bytes: &[u8]) -> &'static str {
    let start = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(start);
    if start.starts_with(b"glTF")
        || (text.trim_start().starts_with('{') && text.contains("\"asset\""))
    {
        "gltf"
    } else if start.starts_with(b"ply") {
        "ply"
    } else if text.trim_start().starts_with("solid") || binary_stl_size(bytes) == Some(bytes.len())
    {
        "stl"
    } else {
        "obj"
    }
}

/// The size a binary STL with the triangle count in its header would have.
fn binary_stl_size(bytes: &[u8]) -> Option<usize> {
    let count = u32::from_le_bytes(bytes.get(80..84)?.try_into().ok()?);
    Some(84 + 50 * count as usize)
}

fn stl(bytes: &[u8]) -> Result<Model, String> {
    let mesh = stl_io::read_stl(&mut Cursor::new(bytes))
        .map_err(|e| format!("not a readable STL file: {e}"))?;
    let mut m = Model {
        positions: mesh.vertices.iter().map(|v| v.0).collect(),
        normals: vec![],
        colors: vec![PLAIN; mesh.vertices.len()],
        indices: vec![],
    };
    for face in &mesh.faces {
        let [a, b, c] = face.vertices;
        if a.max(b).max(c) >= m.positions.len() {
            return Err("an STL triangle names a corner that is not there".into());
        }
        // STL files often wind faces against their stored normal; trust the normal.
        let wound = cross(
            sub3(m.positions[b], m.positions[a]),
            sub3(m.positions[c], m.positions[a]),
        );
        let tri = if dot(wound, face.normal.0) < 0.0 {
            [a, c, b]
        } else {
            [a, b, c]
        };
        m.indices.extend(tri.map(|i| i as u32));
    }
    check_finite(&m)?;
    m.smooth_normals();
    Ok(m)
}

fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn ply(bytes: &[u8]) -> Result<Opened, String> {
    use ply_rs_bw::parser::Parser;
    use ply_rs_bw::ply::{DefaultElement, Property};

    let file = Parser::<DefaultElement>::new()
        .read_ply(&mut Cursor::new(bytes))
        .map_err(|e| format!("not a readable PLY file: {e}"))?;
    let scalar = |p: &Property| -> Option<f32> {
        Some(match *p {
            Property::Char(v) => v as f32,
            Property::UChar(v) => v as f32,
            Property::Short(v) => v as f32,
            Property::UShort(v) => v as f32,
            Property::Int(v) => v as f32,
            Property::UInt(v) => v as f32,
            Property::Float(v) => v,
            Property::Double(v) => v as f32,
            _ => return None,
        })
    };
    let list = |p: &Property| -> Option<Vec<i64>> {
        Some(match p {
            Property::ListChar(v) => v.iter().map(|&i| i as i64).collect(),
            Property::ListUChar(v) => v.iter().map(|&i| i as i64).collect(),
            Property::ListShort(v) => v.iter().map(|&i| i as i64).collect(),
            Property::ListUShort(v) => v.iter().map(|&i| i as i64).collect(),
            Property::ListInt(v) => v.iter().map(|&i| i as i64).collect(),
            Property::ListUInt(v) => v.iter().map(|&i| i as i64).collect(),
            _ => return None,
        })
    };
    let vertices = file
        .payload
        .get("vertex")
        .ok_or("the PLY file has no vertices")?;
    let mut m = Model::default();
    let mut has_normals = true;
    for v in vertices {
        let get = |k: &str| v.get(k).and_then(scalar);
        let (Some(x), Some(y), Some(z)) = (get("x"), get("y"), get("z")) else {
            return Err("a PLY vertex has no x, y and z".into());
        };
        m.positions.push([x, y, z]);
        match (get("nx"), get("ny"), get("nz")) {
            (Some(a), Some(b), Some(c)) => m.normals.push(normalize([a, b, c])),
            _ => has_normals = false,
        }
        // Colors are bytes, or floats from 0 to 1.
        let channel = |k: &str, short: &str| match v.get(k).or_else(|| v.get(short)) {
            Some(p @ (Property::Float(_) | Property::Double(_))) => {
                scalar(p).map(|f| (f.clamp(0.0, 1.0) * 255.0) as u8)
            }
            Some(p) => scalar(p).map(|f| f.clamp(0.0, 255.0) as u8),
            None => None,
        };
        m.colors.push(
            match (
                channel("red", "r"),
                channel("green", "g"),
                channel("blue", "b"),
            ) {
                (Some(r), Some(g), Some(b)) => [r, g, b, 255],
                _ => PLAIN,
            },
        );
    }
    let faces = file
        .payload
        .get("face")
        .ok_or("the PLY file has only points, no faces")?;
    let n = m.positions.len() as i64;
    for f in faces {
        let corners = f
            .get("vertex_indices")
            .or_else(|| f.get("vertex_index"))
            .and_then(list)
            .ok_or("a PLY face has no vertex list")?;
        if corners.iter().any(|&i| !(0..n).contains(&i)) {
            return Err("a PLY face names a vertex that is not there".into());
        }
        for k in 1..corners.len().saturating_sub(1) {
            m.indices
                .extend([corners[0], corners[k], corners[k + 1]].map(|i| i as u32));
        }
    }
    check_finite(&m)?;
    if !has_normals {
        m.smooth_normals();
    }
    Ok(Opened {
        model: m,
        flat: false,
    })
}

/// A 4x4 matrix in glTF's column-major order.
type Mat4 = [[f32; 4]; 4];

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for (c, column) in m.iter_mut().enumerate() {
        for (r, cell) in column.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    m
}

fn transform_point(m: &Mat4, p: V3) -> V3 {
    [0, 1, 2].map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

fn transform_direction(m: &Mat4, v: V3) -> V3 {
    [0, 1, 2].map(|r| m[0][r] * v[0] + m[1][r] * v[1] + m[2][r] * v[2])
}

/// Whether the matrix turns the model inside out, as a mirror does.
fn mirrors(m: &Mat4) -> bool {
    let col = |c: usize| [m[c][0], m[c][1], m[c][2]];
    dot(col(0), cross(col(1), col(2))) < 0.0
}

const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn gltf(bytes: &[u8]) -> Result<Model, String> {
    use base64::Engine;
    use gltf::buffer::Source;

    let file =
        gltf::Gltf::from_slice(bytes).map_err(|e| format!("not a readable glTF file: {e}"))?;
    let mut buffers = vec![];
    for buffer in file.document.buffers() {
        let data = match buffer.source() {
            Source::Bin => file
                .blob
                .clone()
                .ok_or("the glTF file names a binary chunk it does not have")?,
            Source::Uri(uri) => {
                let Some((_, data)) = uri
                    .strip_prefix("data:")
                    .and_then(|u| u.split_once(";base64,"))
                else {
                    return Err(format!(
                        "the glTF file needs {uri} beside it; open a .glb, or a .gltf with its data inside"
                    ));
                };
                base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|_| "a glTF data URI is not valid base64".to_string())?
            }
        };
        if data.len() < buffer.length() {
            return Err("a glTF buffer is shorter than it says".into());
        }
        buffers.push(data);
    }

    let mut m = Model::default();
    // Pictures by image number, read once. One that cannot be read leaves the color plain.
    let mut images: std::collections::HashMap<usize, Option<Image>> = Default::default();
    let mut add_mesh = |mesh: gltf::Mesh, at: &Mat4| -> Result<(), String> {
        for primitive in mesh.primitives() {
            use gltf::mesh::Mode;
            let reader = primitive.reader(|b| buffers.get(b.index()).map(|d| d.as_slice()));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let base = m.positions.len() as u32;
            let positions: Vec<V3> = positions.collect();
            let count = positions.len();
            let factor = primitive
                .material()
                .pbr_metallic_roughness()
                .base_color_factor();
            let colors: Vec<[f32; 4]> = match reader.read_colors(0) {
                Some(c) => c.into_rgba_f32().collect(),
                None => vec![[1.0; 4]; count],
            };
            if colors.len() != count {
                return Err("a glTF mesh has more or fewer colors than corners".into());
            }
            let texture = primitive
                .material()
                .pbr_metallic_roughness()
                .base_color_texture()
                .and_then(|info| {
                    let image = info.texture().source();
                    let n = image.index();
                    images.entry(n).or_insert_with(|| {
                        image_bytes(&image, &buffers).and_then(|b| Image::decode(&b).ok())
                    });
                    let uv: Vec<[f32; 2]> = reader
                        .read_tex_coords(info.tex_coord())?
                        .into_f32()
                        .collect();
                    (uv.len() == count).then_some((n, uv))
                });
            let texture = texture
                .as_ref()
                .and_then(|(n, uv)| Some((images.get(n)?.as_ref()?, uv)));
            let normals: Option<Vec<V3>> = reader.read_normals().map(|n| n.collect());
            let indices: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..count as u32).collect(),
            };
            if indices.iter().any(|&i| i as usize >= count) {
                return Err("a glTF mesh names a corner that is not there".into());
            }
            let triangles: Vec<[u32; 3]> = match primitive.mode() {
                Mode::Triangles => indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| [t[0], t[1], t[2]])
                    .collect(),
                Mode::TriangleStrip => (2..indices.len())
                    .map(|k| {
                        let t = [indices[k - 2], indices[k - 1], indices[k]];
                        if k % 2 == 0 { t } else { [t[1], t[0], t[2]] }
                    })
                    .collect(),
                Mode::TriangleFan => (2..indices.len())
                    .map(|k| [indices[0], indices[k - 1], indices[k]])
                    .collect(),
                // Points and lines have no surface to show.
                _ => continue,
            };
            let mirrored = mirrors(at);
            for (k, &p) in positions.iter().enumerate() {
                m.positions.push(transform_point(at, p));
                m.normals.push(match &normals {
                    Some(n) if n.len() == count => normalize(transform_direction(at, n[k])),
                    _ => [0.0; 3],
                });
                let mut c = colors[k];
                if let Some((image, uv)) = texture {
                    let t = image.sample(uv[k][0], uv[k][1]);
                    c = [0, 1, 2, 3].map(|i| c[i] * t[i]);
                }
                m.colors
                    .push([0, 1, 2, 3].map(|i| ((c[i] * factor[i]).clamp(0.0, 1.0) * 255.0) as u8));
            }
            for [a, b, c] in triangles {
                let t = if mirrored { [a, c, b] } else { [a, b, c] };
                m.indices.extend(t.map(|i| base + i));
            }
        }
        Ok(())
    };

    // Draw the scene's node tree, or every mesh once if the file has no scene.
    let scene = file
        .document
        .default_scene()
        .or_else(|| file.document.scenes().next());
    match scene {
        Some(scene) => {
            let mut stack: Vec<(gltf::Node, Mat4)> = scene.nodes().map(|n| (n, IDENTITY)).collect();
            let mut visited = 0;
            while let Some((node, parent)) = stack.pop() {
                visited += 1;
                if visited > 100_000 {
                    return Err("the glTF scene is too deep".into());
                }
                let at = mul(&parent, &node.transform().matrix());
                if let Some(mesh) = node.mesh() {
                    add_mesh(mesh, &at)?;
                }
                stack.extend(node.children().map(|c| (c, at)));
            }
        }
        None => {
            for mesh in file.document.meshes() {
                add_mesh(mesh, &IDENTITY)?;
            }
        }
    }
    check_finite(&m)?;
    // Corners without normals of their own get smooth ones.
    if m.normals.contains(&[0.0; 3]) {
        let given = m.normals.clone();
        m.smooth_normals();
        for (n, g) in m.normals.iter_mut().zip(given) {
            if g != [0.0; 3] {
                *n = g;
            }
        }
    }
    Ok(m)
}

/// The bytes of a glTF image: from a buffer, or from a data URI.
fn image_bytes(image: &gltf::Image, buffers: &[Vec<u8>]) -> Option<Vec<u8>> {
    use base64::Engine;
    match image.source() {
        gltf::image::Source::View { view, .. } => {
            let data = buffers.get(view.buffer().index())?;
            data.get(view.offset()..view.offset().checked_add(view.length())?)
                .map(<[u8]>::to_vec)
        }
        gltf::image::Source::Uri { uri, .. } => {
            let (_, data) = uri.strip_prefix("data:")?.split_once(";base64,")?;
            base64::engine::general_purpose::STANDARD.decode(data).ok()
        }
    }
}

fn check_finite(m: &Model) -> Result<(), String> {
    if m.positions.iter().flatten().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err("the file has a corner that is not a finite number".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary_stl(triangles: &[[V3; 3]]) -> Vec<u8> {
        let mut b = vec![0u8; 80];
        b.extend((triangles.len() as u32).to_le_bytes());
        for t in triangles {
            let n = normalize(cross(sub3(t[1], t[0]), sub3(t[2], t[0])));
            for v in std::iter::once(n).chain(t.iter().copied()) {
                for x in v {
                    b.extend(x.to_le_bytes());
                }
            }
            b.extend([0, 0]);
        }
        b
    }

    const TRI: [V3; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

    #[test]
    fn reads_binary_and_ascii_stl_sharing_corners() {
        let quad = [TRI, [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]];
        let o = open("part.STL", &binary_stl(&quad)).unwrap();
        assert!(o.flat);
        assert_eq!(
            o.model.positions.len(),
            4,
            "the two triangles share an edge"
        );
        assert_eq!(o.model.triangles(), 2);
        let ascii = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";
        assert_eq!(
            open("t.stl", ascii.as_bytes()).unwrap().model.triangles(),
            1
        );
        // With no extension, the first bytes tell.
        assert_eq!(
            open("download", &binary_stl(&quad))
                .unwrap()
                .model
                .triangles(),
            2
        );
    }

    #[test]
    fn an_stl_face_wound_against_its_normal_is_turned_round() {
        let mut b = binary_stl(&[TRI]);
        // Store the normal as -Z while the corners wind toward +Z.
        b[84 + 8..84 + 12].copy_from_slice(&(-1.0f32).to_le_bytes());
        let m = open("t.stl", &b).unwrap().model;
        assert!(m.normals[0][2] < 0.0);
    }

    #[test]
    fn reads_ascii_ply_with_colors_and_polygons() {
        let src = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n\
                   property uchar red\nproperty uchar green\nproperty uchar blue\n\
                   element face 1\nproperty list uchar int vertex_indices\nend_header\n\
                   0 0 0 255 0 0\n1 0 0 0 255 0\n1 1 0 0 0 255\n0 1 0 9 9 9\n4 0 1 2 3\n";
        let o = open("scan.ply", src.as_bytes()).unwrap();
        assert_eq!(o.model.indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(o.model.colors[1], [0, 255, 0, 255]);
        assert_eq!(o.model.normals[0], [0.0, 0.0, 1.0]);
        let points = "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n";
        assert!(open("cloud.ply", points.as_bytes()).is_err());
        let bad = src.replace("4 0 1 2 3", "3 0 1 7");
        assert!(open("bad.ply", bad.as_bytes()).is_err());
    }

    /// One triangle as glTF JSON with its buffer as a data URI, moved by a node.
    fn gltf_json(node: &str) -> String {
        use base64::Engine;
        let mut data = vec![];
        for x in TRI.iter().flatten() {
            data.extend(x.to_le_bytes());
        }
        let uri = base64::engine::general_purpose::STANDARD.encode(&data);
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0,{node}}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0.5,0,1]}}}}],
            "buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,{uri}"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}]}}"#
        )
    }

    #[test]
    fn reads_gltf_with_embedded_data_node_transforms_and_material_color() {
        let o = open("tri.gltf", gltf_json(r#""translation":[0,0,5]"#).as_bytes()).unwrap();
        let m = o.model;
        assert_eq!(m.triangles(), 1);
        assert_eq!(m.positions[1], [1.0, 0.0, 5.0]);
        assert_eq!(m.colors[0], [255, 127, 0, 255]);
        assert_eq!(m.normals[0], [0.0, 0.0, 1.0]);
        // A mirroring node keeps the face's front facing out.
        let m = open("tri.gltf", gltf_json(r#""scale":[-1,1,1]"#).as_bytes())
            .unwrap()
            .model;
        assert_eq!(m.normals[0], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_gltf_color_texture_colors_each_vertex() {
        use base64::Engine;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        // Red on the left half, blue on the right; the triangle's corners sit at u 0.25
        // and 0.75.
        let png = crate::texture::tests::png_file(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let mut data = vec![];
        for x in TRI.iter().flatten() {
            data.extend(x.to_le_bytes());
        }
        for x in [0.25f32, 0.5, 0.75, 0.5, 0.25, 0.5] {
            data.extend(x.to_le_bytes());
        }
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1}},"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],
            "textures":[{{"source":0}}],
            "images":[{{"uri":"data:image/png;base64,{}"}}],
            "buffers":[{{"byteLength":60,"uri":"data:application/octet-stream;base64,{}"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":24}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},
                         {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}}]}}"#,
            b64(&png),
            b64(&data)
        );
        let m = open("textured.gltf", json.as_bytes()).unwrap().model;
        assert_eq!(
            m.colors,
            vec![[255, 0, 0, 255], [0, 0, 255, 255], [255, 0, 0, 255]]
        );
    }

    #[test]
    fn reads_glb_and_refuses_a_gltf_that_needs_another_file() {
        // A GLB whose JSON uses the binary chunk.
        let json = gltf_json(r#""translation":[0,0,0]"#);
        let (head, tail) = json.split_once(r#""uri":"#).unwrap();
        let json = format!(
            "{}{}",
            head.trim_end_matches(','),
            &tail[tail.find('}').unwrap()..]
        );
        let json = json.replace(r#""byteLength":36,}"#, r#""byteLength":36}"#);
        let mut json = json.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let mut bin = vec![];
        for x in TRI.iter().flatten() {
            bin.extend(x.to_le_bytes());
        }
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
        glb.extend((json.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(&json);
        glb.extend((bin.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(&bin);
        assert_eq!(open("model.glb", &glb).unwrap().model.triangles(), 1);
        assert_eq!(open("model", &glb).unwrap().model.triangles(), 1, "sniffed");

        let external = gltf_json("\"translation\":[0,0,0]")
            .replace("data:application/octet-stream;base64,", "");
        let e = open("scene.gltf", external.as_bytes()).err().unwrap();
        assert!(e.contains(".glb"), "{e}");
    }

    #[test]
    fn obj_without_normals_starts_flat_and_garbage_is_refused() {
        let o = open("box.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        assert!(o.flat);
        assert!(open("x.obj", &[0xff, 0xfe, 0x00]).is_err());
        assert!(open("x.stl", b"solid x\nendsolid x\n").is_err());
        assert!(open("x.glb", b"glTF\x02\0\0\0").is_err());
    }
}
