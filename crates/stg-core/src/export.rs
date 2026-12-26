//! STL and 3MF writers. Both are in millimetres, which slicers assume.

use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rayon::prelude::*;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::mesh::Mesh;

/// File formats we can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Stl,
    ThreeMf,
}

impl Format {
    /// Pick a format from a file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Format> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "stl" => Some(Format::Stl),
            "3mf" => Some(Format::ThreeMf),
            _ => None,
        }
    }
}

/// Write `mesh` to `path`, choosing STL or 3MF from the extension.
pub fn write_file(mesh: &Mesh, path: &Path, name: &str) -> io::Result<()> {
    let format = Format::from_path(path).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "unknown file type: use .stl or .3mf",
        )
    })?;
    replace(path, |file| match format {
        Format::Stl => write_stl(mesh, file),
        Format::ThreeMf => write_3mf(mesh, name, file),
    })
}

/// Write a file beside `path` and only then put it in its place, so that a full
/// disk or closing the app halfway can't ruin what was there before.
fn replace(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    // Of its own for each export, in case two go to the same place at once.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}-{n}.part", std::process::id()));
    let part = PathBuf::from(part);

    let written = File::create(&part).and_then(|file| {
        let mut file = BufWriter::new(file);
        write(&mut file)?;
        file.flush()?;
        file.get_ref().sync_all()
    });
    let done = written.and_then(|()| fs::rename(&part, path));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// Binary STL.
pub fn write_stl<W: Write>(mesh: &Mesh, mut w: W) -> io::Result<()> {
    let mut header = [0u8; 80];
    let tag = b"structure-topology-generator";
    header[..tag.len()].copy_from_slice(tag);
    w.write_all(&header)?;
    w.write_all(&(mesh.triangles.len() as u32).to_le_bytes())?;
    for &t in &mesh.triangles {
        let n = mesh.face_normal(t);
        for f in n.to_array() {
            w.write_all(&f.to_le_bytes())?;
        }
        for i in t {
            for f in mesh.vertices[i as usize].to_array() {
                w.write_all(&f.to_le_bytes())?;
            }
        }
        w.write_all(&[0, 0])?;
    }
    w.flush()
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
</Types>
"#;

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>
"#;

/// 3MF package with a single object. `name` becomes the object's name in the slicer.
pub fn write_3mf<W: Write + Seek>(mesh: &Mesh, name: &str, w: W) -> io::Result<()> {
    let mut zip = ZipWriter::new(w);
    // Level 3 packs over twice as fast as the default for a file 5% bigger.
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(3));
    let err = |e: zip::result::ZipError| io::Error::other(e);

    zip.start_file("[Content_Types].xml", opts).map_err(err)?;
    zip.write_all(CONTENT_TYPES.as_bytes())?;
    zip.start_file("_rels/.rels", opts).map_err(err)?;
    zip.write_all(RELS.as_bytes())?;
    zip.start_file("3D/3dmodel.model", opts).map_err(err)?;
    write_model(mesh, name, &mut zip)?;
    zip.finish().map_err(err)?;
    Ok(())
}

fn write_model<W: Write>(mesh: &Mesh, name: &str, w: &mut W) -> io::Result<()> {
    let mut b = io::BufWriter::new(w);
    writeln!(b, r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
    writeln!(
        b,
        r#"<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">"#
    )?;
    writeln!(
        b,
        r#"<resources><object id="1" type="model" name="{}"><mesh><vertices>"#,
        xml_escape(name)
    )?;
    write_lines(&mut b, &mesh.vertices, |v, out| {
        writeln!(out, r#"<vertex x="{}" y="{}" z="{}"/>"#, v.x, v.y, v.z)
    })?;
    writeln!(b, "</vertices><triangles>")?;
    write_lines(&mut b, &mesh.triangles, |[v1, v2, v3], out| {
        writeln!(out, r#"<triangle v1="{v1}" v2="{v2}" v3="{v3}"/>"#)
    })?;
    writeln!(b, "</triangles></mesh></object></resources>")?;
    writeln!(b, r#"<build><item objectid="1"/></build></model>"#)?;
    b.flush()
}

/// Write something for each item, in order. The text is made on all cores, as
/// that takes longer than writing it.
fn write_lines<T: Sync>(
    w: &mut impl Write,
    items: &[T],
    line: impl Fn(&T, &mut Vec<u8>) -> io::Result<()> + Sync,
) -> io::Result<()> {
    // A part at a time, so it's never all in memory.
    for part in items.chunks(1 << 18) {
        let texts: Vec<Vec<u8>> = part
            .par_chunks(1 << 13)
            .map(|items| {
                let mut out = Vec::new();
                items.iter().try_for_each(|i| line(i, &mut out))?;
                Ok(out)
            })
            .collect::<io::Result<_>>()?;
        texts.iter().try_for_each(|t| w.write_all(t))?;
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use std::io::{Cursor, Read};

    fn tetra() -> Mesh {
        Mesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        }
    }

    #[test]
    fn stl_size_matches_triangle_count() {
        let mut buf = Vec::new();
        write_stl(&tetra(), &mut buf).unwrap();
        assert_eq!(buf.len(), 84 + 50 * 4);
        assert_eq!(u32::from_le_bytes(buf[80..84].try_into().unwrap()), 4);
    }

    #[test]
    fn a_failed_export_leaves_the_old_file() {
        let dir = std::env::temp_dir().join(format!("stg-export-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shape.stl");
        write_file(&tetra(), &path, "first").unwrap();
        let before = fs::read(&path).unwrap();
        assert_eq!(before.len(), 84 + 50 * 4);

        let failed = replace(&path, |file| {
            file.write_all(b"half a file")?;
            Err(io::Error::other("the disk is full"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), before);

        // And a good one takes its place.
        let one = Mesh {
            triangles: vec![[0, 2, 1]],
            ..tetra()
        };
        write_file(&one, &path, "second").unwrap();
        assert_eq!(fs::read(&path).unwrap().len(), 84 + 50);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "left-overs");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn threemf_contains_model() {
        let mut buf = Cursor::new(Vec::new());
        write_3mf(&tetra(), "a <test>", &mut buf).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut model = String::new();
        zip.by_name("3D/3dmodel.model")
            .unwrap()
            .read_to_string(&mut model)
            .unwrap();
        assert_eq!(model.matches("<vertex ").count(), 4);
        assert_eq!(model.matches("<triangle ").count(), 4);
        assert!(model.contains(r#"name="a &lt;test&gt;""#));
        assert!(zip.by_name("[Content_Types].xml").is_ok());
    }
}
