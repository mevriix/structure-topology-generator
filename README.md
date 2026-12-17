# Structure Topology Generator

Procedurally generates forms that connect fixed sections, such as the top and
bottom plates of a desktop speaker stand, for 3D printing as concrete moulds.

Shapes are modelled as **signed distance fields**, which makes smooth organic
blends, hard brutalist cuts and weathering noise easy to combine. They are only
turned into a triangle mesh at the end, for preview and STL/3MF export.

## Status

| Step | What | State |
|---|---|---|
| 1 | Geometry core and command line tool | **done** |
| 2 | Desktop app: parameters, 3D viewport, Generate button | **done** |
| 3 | Styles: organic tendrils, brutalist, weathering | next |
| 4 | Mould output: break-away shell, pour opening, splitting | planned |

## Desktop app

![Desktop app](docs/desktop-app.png)

Install Rust from <https://rustup.rs>, then from this folder:

```sh
cargo run --release -p stg-app
```

The first build takes a few minutes; after that it starts instantly.

- **New shape** (or Space) picks a random seed and generates. **Regenerate**
  (or R) rebuilds with the same seed.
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
- **`style`**: what fills the space. For now only `strands`:
  `count`, `radius_bottom`, `radius_top`, `wander` (sideways bow),
  `wiggle` (small waves), `twist_deg`, `blend` (fillet size), `spread`
  (0 = attach at the centre, 1 = at the edge), `segments`.
- **`resolution`**: voxel size. 1.0 for previews, 0.5 for prints.
- **`printer`**: build volume to check against (defaults to a Bambu Lab P1S).

## Layout

- `crates/stg-core`: the library (SDF primitives, sections, generator,
  surface-nets mesher, STL/3MF export). The desktop app will use it directly.
- `crates/stg-cli`: the `stg` command.
- `crates/stg-app`: the desktop app (egui + wgpu). `examples/snapshot.rs`
  renders the viewport to a PNG without opening a window.

## Notes

- The mesh is the **positive** (the concrete shape). Turning it into a mould
  comes in step 4.
- Very close strands can leave a few "pinch" edges at coarse resolutions; the
  CLI reports them and Bambu Studio repairs them on import. Using `-r 0.5`
  usually removes them.
- Seeds are reproducible forever: the random generator is built in rather than
  borrowed from a crate that might change.
