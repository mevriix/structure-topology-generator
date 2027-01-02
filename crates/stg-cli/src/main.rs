//! `stg`: generate printable forms from the command line.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use stg_core::generator::{Combine, Sculpture, Style};
use stg_core::model::{Apply, Model};
use stg_core::{Params, export, generate, simplify};

mod preview;

/// g/cm³, for rough weights.
const CONCRETE_DENSITY: f32 = 2.4;

#[derive(Parser)]
#[command(
    name = "stg",
    version,
    about = "Procedurally generate forms between fixed sections"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate a shape and export it as STL or 3MF.
    Generate {
        /// TOML parameter file. Anything left out uses the defaults (a speaker stand).
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Override the seed from the config.
        #[arg(short, long)]
        seed: Option<u64>,
        /// Generate this many variations, using consecutive seeds.
        #[arg(short = 'n', long, default_value_t = 1)]
        count: u64,
        /// Pick a random sculpted shape and settings from the seed, keeping the
        /// plates and everything else from the config. If the config combines two
        /// styles, the second one and how they join are random too.
        #[arg(long)]
        random: bool,
        /// Make a headphone stand: a slim column with a rest for the headband.
        /// Changes the height and base to suit, unless the config already
        /// describes one.
        #[arg(long)]
        headphones: bool,
        /// Apply the style to the shape in this file (.stl, .obj or .3mf) instead
        /// of making a stand.
        #[arg(short, long, conflicts_with = "headphones")]
        model: Option<PathBuf>,
        /// How to apply it: made_of, carved, melt_up, torn_open or overgrown.
        #[arg(long, value_parser = way)]
        apply: Option<Apply>,
        /// Override the voxel size in mm (1.0 preview, 0.5 final).
        #[arg(short, long)]
        resolution: Option<f32>,
        /// Leave out triangles that aren't needed to stay this close to the full
        /// mesh, in mm. 0 keeps them all.
        #[arg(short, long, default_value_t = simplify::DEFAULT_TOLERANCE)]
        tolerance: f32,
        /// Output file; the extension (.stl or .3mf) picks the format.
        /// With --count, the seed is added to the name.
        #[arg(short, long, default_value = "shape.3mf")]
        out: PathBuf,
        /// Also save a PNG preview next to the output.
        #[arg(short, long)]
        preview: bool,
    },
    /// Print the default parameters as TOML, as a starting point for a config.
    ExampleConfig,
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::ExampleConfig => print!("{}", toml::to_string_pretty(&Params::default())?),
        Cmd::Generate {
            config,
            seed,
            count,
            random,
            headphones,
            model,
            apply,
            resolution,
            tolerance,
            out,
            preview,
        } => {
            let mut params = match &config {
                Some(path) => {
                    let text = fs::read_to_string(path)
                        .with_context(|| format!("reading {}", path.display()))?;
                    let mut p: Params = toml::from_str(&text)
                        .with_context(|| format!("parsing {}", path.display()))?;
                    if let Some(folder) = path.parent() {
                        p.find_files(folder);
                    }
                    p
                }
                None => Params::default(),
            };
            if let Some(r) = resolution {
                params.resolution = r;
            }
            if headphones {
                params.make_headphone_stand();
            }
            if let Some(file) = &model {
                let (new, _) = Model::open(file).map_err(anyhow::Error::msg)?;
                params.headphones = None;
                params.model = Some(match &params.model {
                    Some(old) => old.replaced_by(new),
                    None => new,
                });
            }
            match (&mut params.model, apply) {
                (Some(m), Some(apply)) => m.apply = apply,
                (None, Some(_)) => {
                    bail!("--apply needs a shape to apply the style to: add --model")
                }
                _ => {}
            }
            let first = seed.unwrap_or(params.seed);
            for s in first..first + count.max(1) {
                params.seed = s;
                if random {
                    params.style = Style::Sculpture(Sculpture::random(s));
                    if params.combine.is_some() {
                        params.combine = Some(Combine::random(s));
                    }
                    params.fit_styles();
                }
                let path = if count > 1 {
                    with_seed(&out, s)
                } else {
                    out.clone()
                };
                run(&params, tolerance, &path, config.as_deref(), preview)?;
            }
        }
    }
    Ok(())
}

fn way(name: &str) -> Result<Apply, String> {
    let plain = |s: &str| s.to_lowercase().replace([' ', '-'], "_");
    let found = Apply::ALL
        .into_iter()
        .find(|a| plain(a.key()) == plain(name));
    found.ok_or_else(|| "use made_of, carved, melt_up, torn_open or overgrown".into())
}

fn run(
    params: &Params,
    tolerance: f32,
    out: &Path,
    config: Option<&Path>,
    preview: bool,
) -> Result<()> {
    let started = Instant::now();
    let mut g = generate(params).map_err(anyhow::Error::msg)?;
    if export::Format::from_path(out).is_none() {
        bail!(
            "unknown output format for {}: use .stl or .3mf",
            out.display()
        );
    }
    let before = g.stats.triangles;
    g.simplify(tolerance);
    let name = format!("stg seed {}", params.seed);
    export::write_file(&g.mesh, out, &name)
        .with_context(|| format!("writing {}", out.display()))?;
    // Save the exact parameters next to the mesh so any shape can be recreated.
    let sidecar = sidecar(out, config);
    fs::write(&sidecar, toml::to_string_pretty(params)?)?;

    if preview {
        preview::render_png(&g.mesh, 800, &out.with_extension("png"))?;
    }

    let s = g.stats;
    let size = s.fit.size;
    println!("{} (seed {})", out.display(), params.seed);
    println!(
        "  size      {:.1} x {:.1} x {:.1} mm",
        size.x, size.y, size.z
    );
    println!(
        "  concrete  {:.0} cm³ (about {:.1} kg)",
        s.volume_cm3,
        s.volume_cm3 * CONCRETE_DENSITY / 1000.0
    );
    println!(
        "  mesh      {} triangles at {:.2} mm voxels{}",
        s.triangles,
        s.voxel,
        if s.bad_edges == 0 {
            ", closed".to_string()
        } else {
            format!(", {} pinch edges (slicer auto-repairs)", s.bad_edges)
        }
    );
    if s.triangles < before {
        println!("  simpler   from {before} triangles, within {tolerance} mm");
    }
    if s.crumbs_removed > 0 {
        println!("  cleanup   removed {} loose crumbs", s.crumbs_removed);
    }
    if s.pieces > 1 {
        println!(
            "  WARNING   {} separate pieces: some parts aren't connected",
            s.pieces
        );
    }
    if s.steady < 5.0 {
        println!("  WARNING   may tip over: the weight would sit past the base");
    }
    println!(
        "  printer   {}",
        if s.fit.fits {
            format!("fits {}", params.printer.name)
        } else {
            format!(
                "TOO BIG for {} ({:.0} x {:.0} x {:.0} mm)",
                params.printer.name,
                s.fit.build_volume.x,
                s.fit.build_volume.y,
                s.fit.build_volume.z
            )
        }
    );
    println!("  params    {}", sidecar.display());
    println!("  took      {:.2?}", started.elapsed());
    Ok(())
}

/// Where to save the parameters: beside the mesh, but never over the config
/// they came from, whose comments and other settings would be lost.
fn sidecar(out: &Path, config: Option<&Path>) -> PathBuf {
    let usual = out.with_extension("toml");
    let same = |config: &Path| match (config.canonicalize(), usual.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if config.is_some_and(same) {
        let mut name = out.file_stem().unwrap_or_default().to_owned();
        name.push("-exact.toml");
        out.with_file_name(name)
    } else {
        usual
    }
}

fn with_seed(path: &Path, seed: u64) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("shape");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("3mf");
    path.with_file_name(format!("{stem}-{seed}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("stg-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("mine.toml");
        fs::write(&config, "seed = 3 # my favourite").unwrap();
        let out = dir.join("mine.3mf");
        assert_eq!(sidecar(&out, Some(&config)), dir.join("mine-exact.toml"));
        assert_eq!(sidecar(&out, None), config);
        let other = dir.join("other.3mf");
        assert_eq!(sidecar(&other, Some(&config)), dir.join("other.toml"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
