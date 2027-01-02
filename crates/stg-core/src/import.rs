//! Reads triangle meshes from STL, OBJ and 3MF files.
//!
//! Files come from all sorts of programs, so nothing in them is trusted: every
//! number and count is checked, and sizes are capped. Holes, overlaps and the
//! like are put right later, in [`crate::solid`].

use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use glam::{Affine3A, Vec3};
use zip::ZipArchive;

use crate::Mesh;

/// File extensions that [`read_file`] understands.
pub const EXTENSIONS: [&str; 3] = ["stl", "obj", "3mf"];

/// Most triangles a file may have.
const MAX_TRIANGLES: usize = 6_000_000;
/// Largest file, and largest part of a 3MF once unpacked, bytes.
const MAX_BYTES: u64 = 1 << 30;
/// Parts inside parts in a 3MF, at most.
const MAX_NESTING: usize = 16;

/// Read a mesh, in the file's own millimetres. STL and OBJ files don't say what
/// unit they're in, so those are taken to be millimetres.
pub fn read_file(path: &Path) -> Result<Mesh, String> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy();
    let kind = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !EXTENSIONS.contains(&kind.as_str()) {
        return Err(format!("{name} isn't an STL, OBJ or 3MF file"));
    }
    let bytes = File::open(path)
        .and_then(|f| {
            let mut bytes = Vec::new();
            f.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(|e| format!("can't open {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{name} is too big: the most is 1 GB"));
    }
    let mesh = match kind.as_str() {
        "stl" => stl(&bytes),
        "obj" => obj(&String::from_utf8_lossy(&bytes)),
        _ => three_mf(&bytes),
    };
    mesh.and_then(checked)
        .map_err(|e| format!("can't read {name}: {e}"))
}

fn checked(mesh: Mesh) -> Result<Mesh, String> {
    if mesh.triangles.is_empty() {
        return Err("there's no shape in it".into());
    }
    let n = mesh.vertices.len();
    if mesh.triangles.iter().flatten().any(|&i| i as usize >= n) {
        return Err("it is damaged (a corner is missing)".into());
    }
    if mesh.vertices.iter().any(|v| !v.is_finite()) {
        return Err("it is damaged (a corner isn't a number)".into());
    }
    Ok(mesh)
}

fn too_many<T>() -> Result<T, String> {
    Err(format!(
        "it has too many triangles: the most is {} million",
        MAX_TRIANGLES / 1_000_000
    ))
}

fn stl(bytes: &[u8]) -> Result<Mesh, String> {
    let count = bytes
        .get(80..84)
        .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")) as usize);
    let size = |n: usize| 84 + 50 * n;
    // Some binary files start with "solid" too, so go by the size first.
    let binary = count.is_some_and(|n| bytes.len() == size(n));
    if !binary && bytes.trim_ascii_start().starts_with(b"solid") {
        return ascii_stl(&String::from_utf8_lossy(bytes));
    }
    let Some(count) = count.filter(|n| bytes.len() >= size(*n)) else {
        return Err("it is cut short".into());
    };
    if count > MAX_TRIANGLES {
        return too_many();
    }
    let (triangles, _) = bytes[84..size(count)].as_chunks::<50>();
    let corners = triangles.iter().flat_map(|t| {
        // After the normal, which many programs leave out.
        let (numbers, _) = t[12..48].as_chunks::<4>();
        let at = |i: usize| f32::from_le_bytes(numbers[i]);
        [0, 3, 6].map(|i| Vec3::new(at(i), at(i + 1), at(i + 2)))
    });
    Ok(soup(corners.collect()))
}

fn ascii_stl(text: &str) -> Result<Mesh, String> {
    let mut corners = Vec::new();
    for line in text.lines() {
        let mut words = line.split_ascii_whitespace();
        if words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("vertex"))
        {
            corners.push(point(words)?);
            if corners.len() > MAX_TRIANGLES * 3 {
                return too_many();
            }
        }
    }
    if corners.len() % 3 != 0 {
        return Err("it is cut short".into());
    }
    Ok(soup(corners))
}

/// Three corners for each triangle, in order.
fn soup(vertices: Vec<Vec3>) -> Mesh {
    let n = vertices.len() as u32 / 3;
    Mesh {
        vertices,
        triangles: (0..n).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect(),
    }
}

fn point<'a>(mut words: impl Iterator<Item = &'a str>) -> Result<Vec3, String> {
    let mut next = || {
        words
            .next()
            .and_then(|w| w.parse::<f32>().ok())
            .ok_or("it is damaged (a corner isn't a number)")
    };
    Ok(Vec3::new(next()?, next()?, next()?))
}

fn obj(text: &str) -> Result<Mesh, String> {
    let mut mesh = Mesh::default();
    let mut face = Vec::new();
    for line in text.lines() {
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("v") => mesh.vertices.push(point(words)?),
            Some("f") => {
                face.clear();
                for w in words {
                    // "corner/texture/normal", counted from 1, or back from the
                    // latest corner if negative.
                    let i = w.split('/').next().and_then(|i| i.parse::<i64>().ok());
                    let n = mesh.vertices.len() as i64;
                    let i = match i {
                        Some(i) if i > 0 => i - 1,
                        Some(i) if i < 0 && -i <= n => n + i,
                        _ => return Err("it is damaged (a face makes no sense)".into()),
                    };
                    face.push(u32::try_from(i).map_err(|_| "it is damaged")?);
                }
                for w in face.windows(2).skip(1) {
                    mesh.triangles.push([face[0], w[0], w[1]]);
                }
                if mesh.triangles.len() > MAX_TRIANGLES {
                    return too_many();
                }
            }
            _ => {}
        }
    }
    Ok(mesh)
}

/// An object in a 3MF: a mesh of its own, or others put together.
#[derive(Default)]
struct Object {
    mesh: Mesh,
    /// The file and number of each, and where it goes.
    parts: Vec<(String, u32, Affine3A)>,
}

/// One of the model files in a 3MF.
#[derive(Default)]
struct Model {
    /// Millimetres to one of its units.
    unit: f32,
    objects: HashMap<u32, Object>,
    /// What's on the plate.
    build: Vec<(String, u32, Affine3A)>,
}

fn three_mf(bytes: &[u8]) -> Result<Mesh, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "it isn't a 3MF file inside")?;
    let root = root_model(&mut zip)?;
    // Bambu Studio and others keep each object in a file of its own.
    let mut models: HashMap<String, Model> = HashMap::new();
    let mut wanted = vec![root.clone()];
    let mut left = MAX_BYTES;
    while let Some(name) = wanted.pop() {
        if models.contains_key(&name) {
            continue;
        }
        let text = unpack(&mut zip, &name, &mut left)?;
        let model = model(&text, &name)?;
        let parts = model.objects.values().flat_map(|o| &o.parts);
        wanted.extend(parts.chain(&model.build).map(|(file, ..)| file.clone()));
        models.insert(name, model);
    }
    let main = &models[&root];
    let mut out = Mesh::default();
    if main.build.is_empty() {
        // Nothing on the plate: take everything there is.
        let mut ids: Vec<u32> = main.objects.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let scale = Affine3A::from_scale(Vec3::splat(main.unit));
            add(&models, &root, id, scale, 0, &mut out)?;
        }
    }
    for (file, id, place) in &main.build {
        let place = Affine3A::from_scale(Vec3::splat(main.unit)) * *place;
        add(&models, file, *id, place, 0, &mut out)?;
    }
    Ok(out)
}

fn add(
    models: &HashMap<String, Model>,
    file: &str,
    id: u32,
    place: Affine3A,
    depth: usize,
    out: &mut Mesh,
) -> Result<(), String> {
    let object = models.get(file).and_then(|m| m.objects.get(&id));
    let Some(object) = object.filter(|_| depth < MAX_NESTING) else {
        return Err("it is damaged (a part is missing)".into());
    };
    if out.triangles.len() + object.mesh.triangles.len() > MAX_TRIANGLES {
        return too_many();
    }
    let first = out.vertices.len() as u32;
    let moved = object.mesh.vertices.iter();
    out.vertices
        .extend(moved.map(|v| place.transform_point3(*v)));
    let mirrored = place.matrix3.determinant() < 0.0;
    out.triangles.extend(object.mesh.triangles.iter().map(|t| {
        let [a, b, c] = t.map(|i| i.saturating_add(first));
        if mirrored { [a, c, b] } else { [a, b, c] }
    }));
    for (file, id, at) in &object.parts {
        add(models, file, *id, place * *at, depth + 1, out)?;
    }
    Ok(())
}

/// The model file that the package says to open first.
fn root_model(zip: &mut ZipArchive<Cursor<&[u8]>>) -> Result<String, String> {
    let rels = unpack(zip, "_rels/.rels", &mut (1 << 20)).unwrap_or_default();
    let named = tags(&rels).find_map(|t| {
        let model = t.get("Type")?.ends_with("/3dmodel");
        t.get("Target").filter(|_| model).map(inside)
    });
    named
        .or_else(|| {
            let names = zip.file_names().filter_map(Result::ok);
            let mut names = names.filter(|n| n.ends_with(".model"));
            names.next().map(|n| n.into_owned())
        })
        .ok_or_else(|| "there's no model in it".into())
}

/// Paths in the package start with a slash, but not in the zip file.
fn inside(path: &str) -> String {
    path.trim_start_matches('/').to_string()
}

/// Unpack a text, as long as it's within what's `left` of the bytes allowed.
fn unpack(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    left: &mut u64,
) -> Result<String, String> {
    let damaged = |_| "it is damaged (a part is missing)".to_string();
    let file = zip.by_name(name).map_err(damaged)?;
    let mut text = Vec::new();
    file.take(*left + 1)
        .read_to_end(&mut text)
        .map_err(|e| format!("it is damaged ({e})"))?;
    *left = left
        .checked_sub(text.len() as u64)
        .ok_or("it is too big once unpacked")?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn model(text: &str, file: &str) -> Result<Model, String> {
    let mut out = Model {
        unit: 1.0,
        ..Default::default()
    };
    let mut current = None;
    let number = |t: &Tag, name: &str| -> Result<u32, String> {
        t.get(name)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("it is damaged (no {name} on a {})", t.name))
    };
    let mut total = 0;
    for t in tags(text) {
        match t.name {
            "model" => {
                out.unit = match t.get("unit").unwrap_or("millimeter") {
                    "micron" => 0.001,
                    "centimeter" => 10.0,
                    "inch" => 25.4,
                    "foot" => 304.8,
                    "meter" => 1000.0,
                    _ => 1.0,
                }
            }
            "object" => {
                let id = number(&t, "id")?;
                out.objects.insert(id, Object::default());
                current = Some(id);
            }
            "item" | "component" => {
                let of = t.get("path").map_or_else(|| file.to_string(), inside);
                let part = (of, number(&t, "objectid")?, transform(&t)?);
                if t.name == "item" {
                    out.build.push(part);
                } else if let Some(o) = current.and_then(|id| out.objects.get_mut(&id)) {
                    o.parts.push(part);
                }
            }
            "vertex" => {
                let Some(o) = current.and_then(|id| out.objects.get_mut(&id)) else {
                    continue;
                };
                let at = ["x", "y", "z"].into_iter().filter_map(|a| t.get(a));
                o.mesh.vertices.push(point(at)?);
            }
            "triangle" => {
                let Some(o) = current.and_then(|id| out.objects.get_mut(&id)) else {
                    continue;
                };
                let corners = [number(&t, "v1")?, number(&t, "v2")?, number(&t, "v3")?];
                o.mesh.triangles.push(corners);
                total += 1;
                if total > MAX_TRIANGLES {
                    return too_many();
                }
            }
            _ => {}
        }
    }
    // Each on its own, as corners that don't exist could turn into those of
    // another part once they're put together.
    for o in out.objects.values() {
        let n = o.mesh.vertices.len();
        if o.mesh.triangles.iter().flatten().any(|&i| i as usize >= n) {
            return Err("it is damaged (a corner is missing)".into());
        }
    }
    Ok(out)
}

fn transform(t: &Tag) -> Result<Affine3A, String> {
    let Some(text) = t.get("transform") else {
        return Ok(Affine3A::IDENTITY);
    };
    let n: Vec<f32> = text
        .split_ascii_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let all: [f32; 12] = n
        .try_into()
        .map_err(|_| "it is damaged (a part is nowhere)")?;
    Ok(Affine3A::from_cols_array(&all))
}

/// An opening tag.
struct Tag<'a> {
    /// Without any prefix.
    name: &'a str,
    rest: &'a str,
}

impl<'a> Tag<'a> {
    /// The value of an attribute, whatever its prefix.
    fn get(&self, name: &str) -> Option<&'a str> {
        let mut rest = self.rest;
        loop {
            let (key, after) = rest.split_once('=')?;
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, next) = after[1..].split_once(quote)?;
            let key = key.trim();
            if key.rsplit(':').next() == Some(name) {
                return Some(value);
            }
            rest = next;
        }
    }
}

/// The opening tags of an XML text, in order. That's all a 3MF needs: it keeps
/// everything in attributes.
fn tags(text: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            let (_, after) = rest.split_once('<')?;
            if let Some(comment) = after.strip_prefix("!--") {
                rest = comment.split_once("-->")?.1;
                continue;
            }
            let (tag, next) = after.split_once('>')?;
            rest = next;
            if tag.starts_with(['/', '?', '!']) {
                continue;
            }
            let tag = tag.trim_end_matches('/');
            let (name, rest) = tag
                .split_once(|c: char| c.is_ascii_whitespace())
                .unwrap_or((tag, ""));
            let name = name.rsplit(':').next().unwrap_or(name);
            return Some(Tag { name, rest });
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::export;

    fn tetra() -> Mesh {
        Mesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        }
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            let options = SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_back_what_it_exports() {
        let mut bytes = Vec::new();
        export::write_stl(&tetra(), &mut bytes).unwrap();
        assert!((stl(&bytes).unwrap().volume() - 1.0 / 6.0).abs() < 1e-6);
        let mut bytes = Cursor::new(Vec::new());
        export::write_3mf(&tetra(), "it's > \"this\"", &mut bytes).unwrap();
        let back = three_mf(&bytes.into_inner()).unwrap();
        assert_eq!(back.vertices, tetra().vertices);
        assert_eq!(back.triangles, tetra().triangles);
    }

    #[test]
    fn reads_text_files() {
        let text = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\n VERTEX 1e1 0 0\n\
                    vertex 0 2.5 0\nendloop\nendfacet\nendsolid";
        let m = stl(text.as_bytes()).unwrap();
        assert_eq!(m.vertices[1], Vec3::X * 10.0);
        // A square, and a triangle counted backwards.
        let m = obj("# hi\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1/1 2//2 3 4\nf -3 -2 -1\n")
            .unwrap();
        assert_eq!(m.triangles, [[0, 1, 2], [0, 2, 3], [1, 2, 3]]);
    }

    #[test]
    fn reads_bambu_style_packages() {
        let part = r#"<model unit="millimeter"><resources><object id="7"><mesh><vertices>
            <vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/>
            </vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object>
            </resources></model>"#;
        let main = r#"<?xml version="1.0"?><!-- <object id="9"/> --><model unit="centimeter">
            <resources><object id="2"><components>
            <component p:path="/3D/Objects/a.model" objectid="7" transform="1 0 0 0 1 0 0 0 1 5 0 0"/>
            </components></object></resources>
            <build><item objectid="2" transform="2 0 0 0 2 0 0 0 2 0 0 1"/></build></model>"#;
        let rels = r#"<Relationships><Relationship Target="/3D/main.model"
            Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
        let files = [
            ("_rels/.rels", rels),
            ("3D/Objects/a.model", part),
            ("3D/main.model", main),
        ];
        let m = three_mf(&zipped(&files)).unwrap();
        assert_eq!(m.vertices[1], Vec3::new(120.0, 0.0, 10.0));
        // Without the part it's damaged, and a part of itself never ends.
        assert!(three_mf(&zipped(&[files[0], files[2]])).is_err());
        let looped = main.replace("Objects/a", "main").replace("\"7\"", "\"2\"");
        assert!(three_mf(&zipped(&[files[0], ("3D/main.model", &looped)])).is_err());
    }

    #[test]
    fn broken_files_are_refused() {
        let mut bytes = Vec::new();
        export::write_stl(&tetra(), &mut bytes).unwrap();
        for cut in [0, 50, 83, 100, bytes.len() - 1] {
            assert!(stl(&bytes[..cut]).and_then(checked).is_err(), "{cut}");
        }
        bytes[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(stl(&bytes).is_err());
        for text in [
            "",
            "v 0 0 0\nf 1 2 3",
            "v 0 0 zero",
            "v 0 0 0\nf 0 0 0",
            "v 0 0 0\nf -2 1 1",
            "v 0 0 nan\nf 1 1 1",
        ] {
            assert!(obj(text).and_then(checked).is_err(), "{text}");
        }
        assert!(three_mf(b"PK nonsense").is_err());
        assert!(read_file(Path::new("shape.step")).is_err());
        assert!(read_file(Path::new("missing.stl")).is_err());
    }
}
