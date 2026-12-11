//! A small Wavefront OBJ reader for the models built into the app. It reads `v` (with
//! the common `v x y z r g b` vertex-color extension), `vn` and `f`, and ignores every
//! other line. Faces with more than three corners are split into a fan. A corner with no
//! normal gets the smooth normal of the vertices around it.

use std::collections::HashMap;

use crate::geom::{Model, V3, normalize};

/// Color of a vertex that names none.
const DEFAULT_COLOR: [u8; 4] = [200, 200, 205, 255];

pub fn parse(src: &str) -> Result<Model, String> {
    let mut positions: Vec<(V3, [u8; 4])> = vec![];
    let mut normals: Vec<V3> = vec![];
    let mut model = Model::default();
    let mut given: Vec<Option<V3>> = vec![];
    // One output vertex per distinct (position, normal) pair.
    let mut seen: HashMap<(usize, Option<usize>), u32> = HashMap::new();

    for (n, line) in src.lines().enumerate() {
        let at = |e: String| format!("line {}: {e}", n + 1);
        let line = line.split('#').next().unwrap_or("");
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => {
                let f = numbers(words).map_err(at)?;
                let color = match f.len() {
                    3 => DEFAULT_COLOR,
                    6 => {
                        let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
                        [c(f[3]), c(f[4]), c(f[5]), 255]
                    }
                    _ => return Err(at("a vertex needs x y z, optionally with r g b".into())),
                };
                positions.push(([f[0], f[1], f[2]], color));
            }
            Some("vn") => {
                let f = numbers(words).map_err(at)?;
                if f.len() != 3 {
                    return Err(at("a normal needs x y z".into()));
                }
                normals.push(normalize([f[0], f[1], f[2]]));
            }
            Some("f") => {
                let mut corners = vec![];
                for word in words {
                    let mut parts = word.split('/');
                    let v = index(parts.next(), positions.len()).map_err(at)?;
                    let _texture = parts.next();
                    let vn = match parts.next() {
                        Some("") | None => None,
                        s => Some(index(s, normals.len()).map_err(at)?),
                    };
                    let next = model.positions.len() as u32;
                    let i = *seen.entry((v, vn)).or_insert_with(|| {
                        model.positions.push(positions[v].0);
                        model.colors.push(positions[v].1);
                        given.push(vn.map(|k| normals[k]));
                        next
                    });
                    corners.push(i);
                }
                if corners.len() < 3 {
                    return Err(at("a face needs at least three corners".into()));
                }
                for k in 1..corners.len() - 1 {
                    model
                        .indices
                        .extend([corners[0], corners[k], corners[k + 1]]);
                }
            }
            _ => {}
        }
    }
    if model.indices.is_empty() {
        return Err("no faces".into());
    }
    model.smooth_normals();
    for (n, g) in model.normals.iter_mut().zip(given) {
        if let Some(g) = g {
            *n = g;
        }
    }
    Ok(model)
}

fn numbers<'a>(words: impl Iterator<Item = &'a str>) -> Result<Vec<f32>, String> {
    words
        .map(|w| match w.parse::<f32>() {
            Ok(x) if x.is_finite() => Ok(x),
            _ => Err(format!("{w:?} is not a number")),
        })
        .collect()
}

/// An OBJ index into a list of `len` items: 1-based, or negative to count back from the end.
fn index(word: Option<&str>, len: usize) -> Result<usize, String> {
    let word = word.unwrap_or("");
    let i: i64 = word
        .parse()
        .map_err(|_| format!("{word:?} is not an index"))?;
    let i = if i < 0 { len as i64 + i } else { i - 1 };
    if (0..len as i64).contains(&i) {
        Ok(i as usize)
    } else {
        Err(format!("index {word} is out of range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_colors_normals_and_splits_a_quad_into_two_triangles() {
        let m = parse(
            "# a quad\n\
             v 0 0 0 1 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n\
             vn 0 0 2\n\
             o thing\nf 1//1 2//1 3//1 4//1\n",
        )
        .unwrap();
        assert_eq!(m.indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(m.colors[0], [255, 0, 0, 255]);
        assert_eq!(m.colors[1], DEFAULT_COLOR);
        assert_eq!(m.normals[3], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn negative_indices_count_back_and_missing_normals_are_computed() {
        let m = parse("v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3/7 -2 -1\n").unwrap();
        assert_eq!(m.indices, vec![0, 1, 2]);
        assert_eq!(m.normals[0], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_position_used_with_two_normals_becomes_two_vertices() {
        let m = parse("v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvn 0 0 1\nvn 0 1 0\nf 1//1 2//1 3//1\nf 1//2 4//2 2//2\n")
            .unwrap();
        // Vertices 1 and 2 are in both faces, each time with another normal.
        assert_eq!(m.positions.len(), 6);
    }

    #[test]
    fn bad_input_names_the_line() {
        assert!(parse("v 0 0\n").unwrap_err().starts_with("line 1"));
        assert!(
            parse("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4\n")
                .unwrap_err()
                .starts_with("line 4")
        );
        assert!(parse("v 0 0 0\nv 1 0 0\nf 1 2\n").is_err());
        assert!(parse("v 0 0 nan\n").is_err());
        assert_eq!(parse("v 0 0 0\n").unwrap_err(), "no faces");
    }
}
