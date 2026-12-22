# Structure Topology Generator

Procedurally generates forms that connect fixed sections, such as the top and
bottom plates of a desktop speaker stand, for 3D printing and casting.

Shapes are modelled as **signed distance fields**, which makes smooth organic
blends, hard brutalist cuts and weathering noise easy to combine. They are only
turned into a triangle mesh at the end, for preview and STL/3MF export.

## Status

| Step | What | State |
|---|---|---|
| 1 | Geometry core and command line tool | **done** |
| 2 | Desktop app: parameters, 3D viewport, Generate button | **done** |
| 3 | Styles: strands, brutalist, weathering | **done** |
| 4 | Lattices: bar and curved-sheet patterns | **done** |
| 5 | Architecture: eight randomised building types | **done** |

## Styles

| Brutalist | Brutalist, weathered |
|---|---|
| ![Brutalist](docs/brutalist.png) | ![Weathered](docs/weathered-brutalist.png) |

- **Strands**: smooth curving columns between the plates.
- **Brutalist**: stacked slabs on piers and fins, chamfered edges, optional
  solid core and voids punched through. Piers always stand fully on the slabs
  above and below, so nothing floats.
- **Lattice**: repeating cells that follow the plates, in six patterns. The
  *cross-braced*, *diamond*, *octet truss* and *cubic grid* patterns are made of
  round bars; *gyroid* and *Schwarz P* are curved sheets. Cell size, thickness,
  waist, twist and irregularity are adjustable.
- **Architecture**: eight building types, described below.
- **Weathering** (any style): erosion gouges, pits and cracks. It only ever
  removes material, keeps the top and bottom faces flat by default, and loose
  crumbs it cuts off are deleted automatically. Use a 0.5 mm export voxel for
  fine cracks.

![Building types](docs/architecture.png)

The **Architecture** style draws on concrete buildings, from sculpted shells to
heavy brutalism. Each type is laid out afresh by the seed:

| Type | What you get |
|---|---|
| *Webbed legs* | smooth legs that pinch together and web into each other |
| *Roof blades* | long arched blades overlapping like shingles, on thin walls |
| *Porous skin* | a hollow, swelling skin with oval openings and many small holes |
| *Vaults* | sweeping arches that leave flared columns, sometimes in two tiers |
| *Ribbed floors* | stepped floors carried on bent, outward-leaning ribs |
| *Carved block* | a heavy block with deep square cuts and projecting masses |
| *Stacked boxes* | long boxes with window bands, stacked crosswise |
| *Curved balconies* | rounded balcony trays sweeping out from a tower |

They share the same sliders: count, thickness, openness, reach (how far parts
lean or cantilever), variation (how much the seed changes) and blend. **Surprise
me** picks a random type, settings and seed in one go.

![Lattice patterns](docs/lattices.png)

If you plan to cast a lattice, *cross-braced* and *diamond* have no level bars,
so at the default settings they have nowhere to trap air when filled upside down
through the bottom plate. Keep bars 6 mm or thicker.

Hard edges stay crisp because the mesher uses dual contouring (*sharp edges*
under Quality; on by default).

## Desktop app

![Desktop app](docs/desktop-app.png)

Install Rust from <https://rustup.rs>, then from this folder:

```sh
cargo run --release -p stg-app
```

The first build takes a few minutes; after that it starts instantly. To open
a saved shape directly: `cargo run --release -p stg-app -- examples/architecture.toml`
(the `.toml` saved next to every export works too).

- **New shape** (or Space) picks a random seed and generates. **Regenerate**
  (or R) rebuilds with the same seed.
- **Surprise me** (or B) picks a random building type with random settings.
- With **Live** ticked, every slider change regenerates straight away.
- **Drag** to orbit, **shift-drag** or right-drag to pan, **scroll** or pinch
  to zoom, **double-click** to frame the shape.
- The blue box is the printer's build volume; it turns red if the shape is too big.
- **Export STL / 3MF…** rebuilds at the export voxel size (0.5 mm by default,
  set under Quality) and writes the mesh plus a `.toml` with its settings.
- **Save / Load settings…** keep parameter sets you like. The app also
  remembers your last settings between launches.

## Command line


```sh
cargo run --release -p stg-cli -- generate --preview -o stand.3mf
```

That writes `stand.3mf` (open it in Bambu Studio), `stand.png` (a preview) and
`stand.toml` (the exact parameters, so you can recreate the shape later).

More examples:

```sh
# Five variations, seeds 20 to 24
cargo run --release -p stg-cli -- generate -s 20 -n 5 -p -o variants/stand.3mf

# Ten random buildings: type and settings both come from the seed
cargo run --release -p stg-cli -- generate --random -n 10 -p -o buildings/shape.3mf

# Your own parameters; start from the defaults
cargo run --release -p stg-cli -- example-config > my-stand.toml
cargo run --release -p stg-cli -- generate -c my-stand.toml -p -o my-stand.3mf

# Final-quality mesh (0.5 mm voxels, a few seconds)
cargo run --release -p stg-cli -- generate -c examples/round-plinth.toml -r 0.5 -o plinth.stl
```

## Parameters

See [`examples/speaker-stand.toml`](examples/speaker-stand.toml) for every
field. All sizes are millimetres. Anything you leave out of a config uses the
default.

- **`height`**: total height including both plates.
- **`bottom` / `top`**: the fixed plates. `profile` is a `circle`, a `rect`
  (with optional `corner_radius`) or a regular `polygon`; each has a
  `thickness`, optional `offset = [x, y]` and `rotation_deg`.
- **`style`**: what fills the space, with `kind` = `strands`, `brutalist`,
  `lattice` or `architecture`. See `examples/` for each one's settings; the
  field comments in `styles.rs`, `lattice.rs` and `architecture.rs` under
  `crates/stg-core/src/` describe them all.
- **`weathering`**: `erosion`, `erosion_scale`, `pitting`, `pit_density`,
  `cracks`, `crack_width`, `crack_scale`, `protect_faces`.
- **`sharp_edges`**: crisp hard edges when meshing (default true).
- **`resolution`**: voxel size. 1.0 for previews, 0.5 for prints.
- **`printer`**: build volume to check against (defaults to a Bambu Lab P1S).

## Layout

- `crates/stg-core`: the library (SDF primitives, sections, generator,
  surface-nets mesher, STL/3MF export). The desktop app will use it directly.
- `crates/stg-cli`: the `stg` command.
- `crates/stg-app`: the desktop app (egui + wgpu). `examples/snapshot.rs`
  renders the viewport to a PNG without opening a window.

## Notes

- The CLI and the app warn if a shape comes out in several separate pieces
  (for example, voids that cut a slab loose).
- Very close strands can leave a few "pinch" edges at coarse resolutions; the
  CLI reports them and Bambu Studio repairs them on import. Using `-r 0.5`
  usually removes them.
- Seeds are reproducible forever: the random generator is built in rather than
  borrowed from a crate that might change.
