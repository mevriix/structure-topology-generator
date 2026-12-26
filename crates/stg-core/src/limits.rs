//! The widest range each setting may have. Far beyond what makes sense for a
//! printed stand, but it keeps a broken settings file, with an infinite height
//! or a billion strands, from running out of memory or never finishing.
//!
//! What suits a particular shape is checked by the `validate` functions.

use crate::generator::{Params, Style};
use crate::section::{Profile, Section};

/// Longest length in any setting, mm.
const LENGTH: f32 = 2000.0;
/// Largest turn, degrees: a hundred times round.
const TURN: f32 = 36_000.0;
/// Most strands, slabs, piers or voids.
const COUNT: u32 = 1000;
/// Most pieces that all strands together are drawn with.
const PIECES: u64 = 20_000;
/// Most sides of a polygon.
const SIDES: u32 = 360;

/// Fails for anything out of range or not a number.
pub(crate) fn check(p: &Params) -> Result<(), String> {
    length("height", p.height)?;
    section("bottom", &p.bottom)?;
    section("top", &p.top)?;
    style("", &p.style)?;
    if let Some(c) = &p.combine {
        style("second style: ", &c.style)?;
    }
    let w = &p.weathering;
    for (name, v) in [
        ("erosion", w.erosion),
        ("erosion scale", w.erosion_scale),
        ("pitting", w.pitting),
        ("pit density", w.pit_density),
        ("cracks", w.cracks),
        ("crack width", w.crack_width),
        ("crack scale", w.crack_scale),
    ] {
        length(name, v)?;
    }
    for v in p.printer.build_volume {
        within("printer build volume", v, 1.0, 10_000.0)?;
    }
    Ok(())
}

fn section(name: &str, s: &Section) -> Result<(), String> {
    let sizes = match s.profile {
        Profile::Circle { radius } => [radius, 0.0, 0.0],
        Profile::Rect {
            width,
            depth,
            corner_radius,
        } => [width, depth, corner_radius],
        Profile::Polygon { sides, radius } => {
            most(&format!("{name} plate sides"), sides, SIDES)?;
            [radius, 0.0, 0.0]
        }
    };
    for v in sizes {
        length(&format!("{name} plate size"), v)?;
    }
    length(&format!("{name} plate thickness"), s.thickness)?;
    for v in s.offset {
        within(&format!("{name} plate offset"), v, -LENGTH, LENGTH)?;
    }
    turn(&format!("{name} plate rotation"), s.rotation_deg)
}

fn style(which: &str, style: &Style) -> Result<(), String> {
    let named = |name: &str| format!("{which}{name}");
    let lengths = |all: &[(&str, f32)]| all.iter().try_for_each(|(n, v)| length(&named(n), *v));
    match style {
        Style::Strands(s) => {
            most(&named("strand count"), s.count, COUNT)?;
            let pieces = u64::from(s.count) * u64::from(s.segments);
            if pieces > PIECES {
                return Err(named(&format!(
                    "{pieces} strand segments in all is too many: the most is {PIECES}"
                )));
            }
            lengths(&[
                ("strand radius", s.radius_bottom),
                ("strand radius", s.radius_top),
                ("strand wander", s.wander),
                ("strand wiggle", s.wiggle),
                ("strand blend", s.blend),
                ("strand spread", s.spread),
            ])?;
            turn(&named("strand twist"), s.twist_deg)
        }
        Style::Brutalist(b) => {
            most(&named("slab count"), b.levels, COUNT)?;
            most(&named("pier count"), b.piers, COUNT)?;
            most(&named("void count"), b.voids, COUNT)?;
            lengths(&[
                ("pier size", b.pier_size),
                ("fins", b.fins),
                ("slab thickness", b.slab_thickness),
                ("slab scale", b.slab_scale),
                ("slab shift", b.shift),
                ("core", b.core),
                ("chamfer", b.chamfer),
                ("blend", b.blend),
            ])?;
            turn(&named("slab rotation"), b.rotation_step)?;
            turn(&named("slab rotation"), b.rotation_jitter)
        }
        Style::Lattice(l) => {
            lengths(&[
                ("lattice cell", l.cell),
                ("lattice cell height", l.cell_height),
                ("lattice thickness", l.thickness_bottom),
                ("lattice thickness", l.thickness_top),
                ("lattice blend", l.blend),
                ("lattice irregularity", l.irregularity),
            ])?;
            turn(&named("lattice twist"), l.twist_deg)
        }
        // Its own check has a range for everything.
        Style::Sculpture(_) => Ok(()),
    }
}

fn length(name: &str, v: f32) -> Result<(), String> {
    within(name, v, 0.0, LENGTH)
}

fn turn(name: &str, v: f32) -> Result<(), String> {
    within(name, v, -TURN, TURN)
}

fn within(name: &str, v: f32, lo: f32, hi: f32) -> Result<(), String> {
    // Not a number is never in range.
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("{name} must be between {lo} and {hi}, not {v}"))
    }
}

fn most(name: &str, v: u32, hi: u32) -> Result<(), String> {
    if v <= hi {
        Ok(())
    } else {
        Err(format!("{name} can be at most {hi}, not {v}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_settings_files_are_refused() {
        // Each of these used to crash, hang or give an empty shape.
        for text in [
            "height = nan",
            "height = inf",
            "height = 1e7",
            "[bottom]\nthickness = 8.0\nprofile = { shape = 'polygon', sides = 4000000000, radius = 60.0 }",
            "[top]\nthickness = 8.0\noffset = [nan, 0.0]\nprofile = { shape = 'circle', radius = 60.0 }",
            "[top]\nthickness = 8.0\nprofile = { shape = 'rect', width = nan, depth = 90.0 }",
            "[style]\nkind = 'strands'\nradius_top = nan",
            "[style]\nkind = 'strands'\ncount = 4000000000\nsegments = 4000000000",
            "[style]\nkind = 'strands'\ncount = 1000\nsegments = 1000",
            "[style]\nkind = 'brutalist'\nlevels = 4000000000",
            "[style]\nkind = 'lattice'\ntwist_deg = inf",
            "[combine.style]\nkind = 'brutalist'\npiers = 4000000000",
            "[weathering]\nerosion = nan",
            "[printer]\nname = 'x'\nbuild_volume = [256.0, inf, 256.0]",
        ] {
            let p: Params = toml::from_str(text).unwrap();
            assert!(p.validate().is_err(), "{text}");
        }
        assert!(Params::default().validate().is_ok());
    }
}
