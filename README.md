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
| 5 | Sculpted: eighteen randomised, richly detailed shapes | **done** |
| 6 | Combining any two styles in one shape | **done** |
| 7 | Headphone stands | **done** |
| 8 | Applying styles to imported shapes | **done** |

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
- **Sculpted**: eighteen detailed shapes, described below.
- **Weathering** (any style): erosion gouges, pits and cracks. It only ever
  removes material, keeps the top and bottom faces flat by default, and loose
  crumbs it cuts off are deleted automatically. Use a 0.5 mm export voxel for
  fine cracks.

![Sculpted shapes](docs/sculptures.png)

![More sculpted shapes](docs/sculptures-new.png)

The **Sculpted** style takes its mood from expressive concrete architecture
(mass, sweep, rhythm, texture) without looking like buildings:

| Shape | What you get |
|---|---|
| *Sinew* | crossing limbs that web into each other, laced with fine strands |
| *Blades* | folded blades sweeping round a spine in overlapping wings |
| *Pores* | a billowing skin with tilted mouths and drifts of small holes |
| *Sweeps* | twisting shells between scooped hollows, lined with contours |
| *Ribs* | a cage of thin ribs whose edge rolls like a wave |
| *Carved* | a leaning monolith cut into ever smaller recesses, with board marks |
| *Stacked* | tilted blocks of all sizes wedged around a core |
| *Strata* | flowing layers, each with its own outline |
| *Rupture* | a hard block split open by something soft swelling out of the cracks |
| *Fold* | a creased, faceted skin like folded paper |
| *Shards* | a burst of pointed crystals |
| *Drape* | heavy cloth gathered at the waist and twisting |
| *Basalt* | six-sided columns stepping up from below and hanging from above |
| *Fracture* | a block broken into chunks that have shifted apart |
| *Pebbles* | smooth stones piled and pressed together |
| *Foam* | an irregular, bone-like web |
| *Drip* | melted wax and stalactites |
| *Ribbon* | wide flat bands sweeping round each other |

They share the same sliders: count, thickness, openness, reach (how far parts
lean, twist or fling out), variation (how much the seed changes), detail and
blend. **Surprise me** picks a random shape, settings and seed in one go.

The finest detail needs a fine mesh: preview at 1 mm and export at 0.5 mm.
Ribs, blades and small holes are only a few millimetres across by default,
which is thin for casting; raise *thickness* if you plan to pour concrete.

![Lattice patterns](docs/lattices.png)

If you plan to cast a lattice, *cross-braced* and *diamond* have no level bars,
so at the default settings they have nowhere to trap air when filled upside down
through the bottom plate. Keep bars 6 mm or thicker.

Hard edges stay crisp because the mesher uses dual contouring (*sharp edges*
under Finish; on by default).

Points and rims that taper to nothing print as blobs or snap off, so they are
blunted where they get thinner than *thinnest tip* (under Finish; 1.5 mm by
default, 0 turns it off). Square edges stay sharp, and thin strands and skins
that hold parts together are left alone.

## Combining styles

![Combined styles](docs/combined.png)

Any two styles can share one shape (the **Mix** tab in the app):

| Way | What you get |
|---|---|
| *Melt up* | the first style turns into the second as it rises |
| *Melt across* | the first turns into the second from side to side, in any direction |
| *Torn open* | the first is ripped open in patches, with the second inside |
| *Overgrown* | the second creeps up over the skin of the first; lattices show best |

*Amount* sets how much the second style takes over, *softness* how gradually the
two meet, and *wander* how far the line between them strays. Both styles keep all
their own settings, and *Swap the two styles* trades their places. While a second
style is on, **Surprise me** randomises that and the way they join too. With *Melt
up*, speaker arms match the style at the top; otherwise feet and arms match the
first style.

## Headphone stands

![Headphone stands](docs/headphone-stands.png)

Pick **Headphones** under *What to make* on the **Form** tab. Any style, or
two combined, then fills a slim column that widens towards a base and a curved
rest for the headband. The bottom row above shows the six ready-made rests.

- **Column** (Form tab): width and depth at its narrowest, how far it widens at
  the foot and the top, and how far up the narrowest point is.
- **Headband rest** (Top tab): start from *Arch*, *Saddle*, *Cradle*, *Dome*,
  *Wings* or *Bar*, then change its curve along and across the band, lips,
  widening at the ends, size, corners and edges.
- *Fill underneath* slopes the underside in to the column at 45°, so the rest
  itself prints without supports. Some styles have overhangs of their own.
- The base takes feet as before. **Position** sets the height, and moves or tilts
  the rest.
- Weathering leaves the rest smooth unless you untick *Keep top and bottom faces
  flat*.

Each kind of stand keeps its own sizes while the app is open, so you can switch
back and forth. On the command line, add `--headphones`, or start from
[`examples/headphone-stand.toml`](examples/headphone-stand.toml).

## Your own shapes

![Styles applied to an imported shape](docs/own-shapes.png)

Pick **My own shape** under *What to make*, then choose an STL, OBJ or 3MF file,
or drop one on the window. Any style, or two combined, is then applied to it:

| Way | What you get |
|---|---|
| *Made of it* | your shape, built out of the style |
| *Carved* | the style cut into the surface, solid inside |
| *Melt up* | your shape turns into the style as it rises |
| *Torn open* | ripped open in patches, with the style inside |
| *Overgrown* | the style creeps up over the surface; lattices show best |

- **Tip over** turns shapes that lie on their back. The **My shape** tab (in
  advanced mode) has exact turns, the size, and **flatten bottom** for shapes
  that don't stand by themselves.
- *Style size* makes the whole pattern finer or coarser. Styles other than
  lattices lean and narrow along with your shape; *style width* sets how far
  they fill it.
- *Thin parts* keeps ears, handles and the like solid, so they don't come off.
  If the app still reports separate pieces, raise it or lower *style size*.
- STL and OBJ files don't say which unit they use. Shapes under 30 mm or over
  250 mm long come in at 150 mm; change that with *longest side*.
- Holes are closed, and parts that overlap are merged into one solid. Merging
  loses details smaller than about 1/300 of the shape (1/180 if it has gaps that
  can't be closed).
- Settings remember where the file is, not the shape itself. To move them to
  another computer, keep the file in the same folder as the settings.

On the command line: `stg generate --model bunny.stl --apply torn_open`.

The shape in the picture is the Stanford Bunny, from the Stanford 3D Scanning
Repository.

## Desktop app

![Desktop app](docs/desktop-app.png)

**Windows**: download
[StructureTopologyGenerator.exe](https://github.com/mevriix/structure-topology-generator/releases/latest/download/StructureTopologyGenerator.exe)
and double-click it. It is one file with nothing to install, rebuilt every time
`main` changes. Because it isn't code-signed, Windows may show "Windows
protected your PC" the first time: choose *More info*, then *Run anyway*.

**Mac, Linux, or from source**: install Rust from <https://rustup.rs>, then from this folder:

```sh
cargo run --release -p stg-app
```

The first build takes a few minutes; after that it starts instantly. To open
a saved shape directly: `cargo run --release -p stg-app -- examples/sculpture.toml`
(the `.toml` saved next to every export works too).

- **New shape** (or Space) picks a random seed and generates. **Regenerate**
  (or R) rebuilds with the same seed.
- **Surprise me** (or B) picks a random sculpted shape with random settings.
- With **Live** ticked, every slider change regenerates straight away: first a
  rough draft, then the full detail.
- **Simple** and **Advanced** switch between a few sliders and every setting. The
  app opens in simple mode and remembers which you used last. See
  [Simple mode](#simple-mode).
- In advanced mode, settings are in six tabs: **Form** (style and shape), **Mix** (a second
  style), **Top** and **Bottom**
  (each plate's size, arms or feet), **Position**, and **Finish** (weathering
  and mesh quality). To go straight to one, type part of its name in **Find a
  setting** (Ctrl+F or Cmd+F), such as "chamfer" or "bottom width".
- The **Position** tab sets the distance between the plates, and slides or tilts
  the top one. The form follows, and stays joined to both. If the plates would
  touch, the app says how far apart they need to be. Size, shape, thickness and
  rotation are set for each plate separately.
- **Flat ↔ blended**, for each plate: 0% is a flat plate. Moving it up opens the
  plate into a web and grows feet at the bottom, and a cradle with arms around
  the speaker at the top (sized to the speaker's base). Every style makes its own
  kind: fins for Ribs, leaves for Blades, layers for Strata, trusses for lattices
  and so on. For the arms you can set the **height up the sides**, slide them
  from the **corners** to the middle of the **sides**, and **fill along sides**
  from single arms to a wall; the front stays clear. Each side and foot is grown
  from the seed, so none repeats: press **New shape** for a different set. The
  app warns if a speaker's weight would sit too close to the edge of the base.
- **Drag** to orbit, **shift-drag** or right-drag to pan, **scroll** or pinch
  to zoom, **double-click** to frame the shape.
- The shape is shown as cast concrete under studio light, with real shadows. The
  light turns with your view, so the side you look at is always lit. The mottled
  colour is only for show: it isn't part of the exported shape.
- The blue box is the printer's build volume; it turns red if the shape is too big.
- **Export STL / 3MF…** rebuilds at the export voxel size (0.5 mm by default,
  set under Finish) and writes the mesh plus a `.toml` with its settings. It
  leaves out triangles that make no difference, usually 70 to 95% of them: flat
  parts get a few big ones, and curves and edges keep as many as they need.
  **Export tolerance**, also under Finish, is how far the surface may move for
  that (0.02 mm by default, 0 keeps every triangle).
- **★ Presets** shows 21 ready-made shapes as pictures; click one to use it,
  then change anything you like. To keep your own, type a name there and press
  **Save**. Tick **Keep my plates** to take only the style, feet and arms from a
  preset and leave your plate sizes and positions alone. **Undo preset** goes
  back to what you had before.
- **Save / Load settings…** write the settings to a file of your choice, to share
  or use on the command line. The app also
  remembers your last settings between launches.

![Presets](docs/presets.png)

![Plate positions](docs/plate-positions.png)

![Flowing ends](docs/flowing-ends.png)

![Feet and arms for the newer shapes](docs/sculptures-new-ends.png)

### Simple mode

![Simple mode](docs/simple-mode.png)

Pick a picture to start from, then shape it with sliders that each move several
settings together:

| Slider | Changes |
|---|---|
| *Airy ↔ Heavy* | thickness and openness |
| *Calm ↔ Wild* | how far parts lean, twist and shift, and how uneven they are |
| *Crisp ↔ Soft* | how much parts melt into each other |
| *Plain ↔ Intricate* | how many parts there are, and their fine detail |
| *New ↔ Ancient* | erosion, pits and cracks together |
| *Flat base ↔ Feet*, *Flat top ↔ Arms* | how far each plate grows into the shape |

![What the sliders do](docs/simple-sliders.png)

For a headphone stand, choose it under **What to make**. The pictures are then
headphone stands, *Slim ↔ Sturdy* takes the place of the arms, and you can pick
the curve of the headband rest.

![Headphone stands in simple mode](docs/simple-headphones.png)

Hover over a slider to see which settings it moves; that depends on the style.
Both modes work on the same settings, so you can rough out a look in simple mode
and fine-tune it in advanced mode, or the other way round. Moving a slider back
to where it was brings back the exact settings from before, as long as nothing
else but the seed was changed in between. Picking a picture keeps your sizes, and
**Undo pick** goes back to what you had.

## Command line


```sh
cargo run --release -p stg-cli -- generate --preview -o stand.3mf
```

That writes `stand.3mf` (open it in Bambu Studio), `stand.png` (a preview) and
`stand.toml` (the exact parameters, so you can recreate the shape later). If
`stand.toml` is the config you passed with `-c`, it's left alone and the
parameters go to `stand-exact.toml`.

More examples:

```sh
# Five variations, seeds 20 to 24
cargo run --release -p stg-cli -- generate -s 20 -n 5 -p -o variants/stand.3mf

# Ten random sculpted shapes: shape and settings both come from the seed
cargo run --release -p stg-cli -- generate --random -n 10 -p -o random/shape.3mf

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

- **`height`**: total height including both plates (before any tilt).
- **`top_tilt_deg`**: `[x, y]` tilt of the top plate in degrees. Positive x
  raises its back edge, positive y its left edge. The form bends to follow.
- **`bottom` / `top`**: the fixed plates. `profile` is a `circle`, a `rect`
  (with optional `corner_radius`) or a regular `polygon`; each has a
  `thickness`, optional `offset = [x, y]` and `rotation_deg`.
  Add `end = { blend = 1.0, limbs = 4, rise = 60.0, reach = 3.0 }` to turn a
  plate into feet or arms; `blend` runs from 0 (flat) to 1. Arms also take
  `place` (0 = corners, 1 = middle of the sides) and `cover` (0 = single arms,
  1 = a wall along the sides). See
  [`examples/flowing.toml`](examples/flowing.toml).
- **`style`**: what fills the space, with `kind` = `strands`, `brutalist`,
  `lattice` or `sculpture`. See `examples/` for each one's settings; the
  field comments in `styles.rs`, `lattice.rs` and `sculpture.rs` under
  `crates/stg-core/src/` describe them all.
- **`combine`**: an optional second style. `way` is `melt_up`, `melt_across`,
  `torn_open` or `overgrown`; `amount`, `softness` and `wander` run from 0 to 1;
  `direction_deg` turns `melt_across`; `[combine.style]` takes the same settings
  as `style`. See [`examples/combined.toml`](examples/combined.toml).
- **`headphones`**: makes a headphone stand, with `[headphones.column]` and
  `[headphones.rest]` in place of the top plate. See
  [`examples/headphone-stand.toml`](examples/headphone-stand.toml).
- **`model`**: applies the style to a shape from a `file` (relative to the
  settings file) in place of making a stand. `apply` is `made_of`, `carved`,
  `melt_up`, `torn_open` or `overgrown`; `size` is its longest side; `turn_deg`
  turns it about x, y and z; `pattern` scales the style. The field comments in
  `crates/stg-core/src/model.rs` describe the rest.
- **`weathering`**: `erosion`, `erosion_scale`, `pitting`, `pit_density`,
  `cracks`, `crack_width`, `crack_scale`, `protect_faces`.
- **`sharp_edges`**: crisp hard edges when meshing (default true).
- **`resolution`**: voxel size. 1.0 for previews, 0.5 for prints.
- **`printer`**: build volume to check against (defaults to a Bambu Lab P1S).

## Layout

- `crates/stg-core`: the library (SDF primitives, sections, generator,
  surface-nets mesher, simplifier, STL/3MF export). The desktop app will use it directly.
- `crates/stg-cli`: the `stg` command.
- `crates/stg-app`: the desktop app (egui + wgpu). `examples/snapshot.rs`
  renders the viewport to a PNG without opening a window.

## Notes

- The CLI and the app warn if a shape comes out in several separate pieces
  (for example, voids that cut a slab loose).
- Very close strands can leave a few "pinch" edges at coarse resolutions; the
  CLI reports them and Bambu Studio repairs them on import. Using `-r 0.5`
  usually removes them.
- `cargo run --release -p stg-app --example preset_pictures` draws the pictures
  of the ready-made presets again. They're built into the app, so run it after
  changing or adding a preset.
- `cargo run --release -p stg-core --example simplify -- 0.02,0.05 examples/*.toml`
  shows how many triangles an export saves at each tolerance, and measures how
  far it strays from the full mesh.
- `cargo run --release -p stg-core --example bench -- 1.5` times every kind of
  shape and fingerprints its mesh, to check that a speed-up changes nothing.
- Seeds are reproducible forever: the random generator is built in rather than
  borrowed from a crate that might change.
