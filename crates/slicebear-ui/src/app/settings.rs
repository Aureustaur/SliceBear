//! Print, filament and printer settings pages for the desktop app.
//!
//! Every page shows a small basic set and keeps the rest behind an `Advanced` fold, has a
//! row search box, and lets the user reset one card at a time. The pages only edit state;
//! `pages.rs` owns the save path.

use super::*;
use crate::pages::{
    infill_pattern_label, sanitize_profile_id, save_filament_edits, save_print_edits_to_machine,
    save_print_edits_to_material, save_printer_edits, section_card, settings_card, SettingsSearch,
    Stage5Settings,
};

/// Draw one settings row only when the search filter matches its label and the row belongs
/// to this pass. `row_hit` keeps a basic row out of the `Advanced` fold, so a row is drawn
/// exactly once: in the basic view, or in the fold.
macro_rules! row {
    ($search:expr, $label:expr, $body:expr) => {
        if $search.row_hit($label) {
            $body
        } else {
            false
        }
    };
}

/// Structured hover help for a setting: what it does plus practical pros and cons.
#[derive(Clone, Copy, Debug)]
pub(super) struct SettingHelp {
    pub summary: &'static str,
    pub pros: &'static str,
    pub cons: &'static str,
}

macro_rules! help {
    ($summary:expr, $pros:expr, $cons:expr) => {
        SettingHelp {
            summary: $summary,
            pros: $pros,
            cons: $cons,
        }
    };
}

/// Plain-English hover help with pros and cons for every setting row, combo box, and quick control.
pub(super) fn setting_help(key: &str) -> Option<SettingHelp> {
    let entry = match key {
        "Preset" => help!(
            "Chooses the overall quality/speed balance profile (Draft, Functional, Strong, Fine).",
            "Quickly swaps layer height, wall count, infill, and speeds together.",
            "Material overrides (e.g., PETG) still override matching preset fields; switching resets unsaved print edits."
        ),
        "Smart Auto-Prepare" => help!(
            "Automatically orients parts for minimal overhangs and packs them onto the build plate.",
            "Saves setup time and minimizes support volume automatically.",
            "May rotate functional parts away from preferred load or grain direction."
        ),
        "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)" => help!(
            "Varies Pressure Advance per feature role (outer walls, inner walls, overhangs, infill).",
            "Keeps outer corners crisp while letting fast infill flow freely.",
            "Requires per-feature PA tuning; wrong values can leave thin seams or corner bulges."
        ),
        "Outer wall PA" => help!(
            "Pressure Advance value used specifically on visible outer perimeters.",
            "Sharpens external corners and seams without disturbing inner moves.",
            "Too high thins corners and weakens corner bonding; too low leaves bulging corners."
        ),
        "Inner wall PA" => help!(
            "Pressure Advance value used on interior perimeter loops.",
            "Keeps inner walls dimensionally clean around holes and infill.",
            "Over-aggressive values can cause minor under-extrusion at sharp direction changes."
        ),
        "Infill PA" => help!(
            "Pressure Advance value used on sparse and solid infill passes.",
            "Prevents corner over-packing during fast infill turnarounds.",
            "High PA slows pressure recovery on very short infill segments."
        ),
        "Overhang PA" => help!(
            "Pressure Advance value applied while bridging or extruding over overhangs.",
            "Reduces blobbing where extruded plastic cools in mid-air.",
            "Excessive PA reduces line overlap on bridging anchors."
        ),
        "First layer PA" => help!(
            "Pressure Advance value emitted exclusively on layer 0.",
            "Tunes corner accuracy independently from upper-layer speed.",
            "High PA on layer 0 can cause micro-gaps at sharp first-layer corners."
        ),
        "Adaptive bed mesh" => help!(
            "Probes only the print footprint bounding box instead of the whole build plate.",
            "Much faster warm-up and higher probe density over small/medium prints.",
            "Requires accurate EXCLUDE_OBJECT bounds and Klipper adaptive mesh support."
        ),
        "Auto-repair meshes" => help!(
            "Automatically welds micro-cracks, removes degenerate/duplicate triangles, unifies outward normals, and fills small boundary holes on import and before slicing.",
            "Fixes broken STL files (open edges, flipped normals, missing caps) so overhangs and contours slice cleanly.",
            "Disable when testing raw un-repaired CAD geometry."
        ),
        "Adaptive layer height" => help!(
            "Dynamically uses thinner layers on shallow curves/slopes and thicker layers on vertical walls.",
            "Smooths stair-stepping on domes, fillets, and angled holes automatically.",
            "Curved/filleted parts can drop near min layer height (e.g., 0.08 mm), easily multiplying print time 2-3x."
        ),
        "Adaptive mesh margin" => help!(
            "Extra padding in mm added around the part footprint for adaptive bed meshing.",
            "Covers skirts, brims, and tree-support feet reliably.",
            "Larger margins add extra probe points and warm-up time."
        ),
        "Arc chordal tolerance" => help!(
            "Maximum geometric deviation in mm allowed when fitting curved moves to G2/G3 arcs.",
            "Balances smooth circular paths against G-code size reduction.",
            "Too loose rounds sharp facets; too tight falls back to dense G1 segments."
        ),
        "Auto model brim" => help!(
            "Minimum width in mm of a first-layer brim added automatically around parts (0 = off unless requested).",
            "Dramatically boosts bed grip on tall, narrow, or warp-prone ASA/PETG prints.",
            "Adds manual brim cleanup after printing and slightly expands the bed footprint."
        ),
        "Auto-arrange part gap" => help!(
            "Minimum XY clearance in mm kept between parts when auto-packing the build plate.",
            "Leaves room for skirts, brims, and tree supports between models.",
            "Too large reduces how many parts fit on one plate."
        ),
        "Auto-start print after upload" => help!(
            "Immediately starts printing once Moonraker or OctoPrint receives the G-code.",
            "One-click workflow straight from slicer to printer.",
            "Zero chance to double-check a clean bed or filament spool before heating begins."
        ),
        "Avoid crossing perimeters" => help!(
            "Detours travel moves around outside walls so nozzles stay inside infill rather than crossing open air.",
            "Cuts outer stringing, blobs, and PETG whiskers on multi-tower parts.",
            "Adds longer travel paths per layer and increases travel time."
        ),
        "Base retraction" => help!(
            "Baseline filament pull-back distance in mm before travel moves.",
            "Suppresses stringing and oozing across open spaces.",
            "Too high pulls molten plastic into the cold zone, risking clogs or gaps on restart."
        ),
        "Bed temperature (°C)" => help!(
            "Steady heated bed temperature in C for layers above layer 0.",
            "Keeps the base stuck flat so corners do not warp mid-print.",
            "Too hot keeps bottom layers soft (elephant foot) and uses extra power."
        ),
        "Bottom solid layers" => help!(
            "Number of solid infill layers printed at the bottom of every downward-facing skin.",
            "Strengthens bottom faces and covers first-layer imperfections.",
            "Combined with slow Solid infill speed, high counts add many slow minutes on wide flat bases."
        ),
        "Branch spacing" => help!(
            "Target spacing in mm between organic tree support branches meeting the overhang.",
            "Closer spacing catches complex ripples cleanly; wider saves filament and time.",
            "Too tight crowds tips; too wide risks sagging between support points."
        ),
        "Bridge fan speed" => help!(
            "Part-cooling fan percentage used specifically on unsupported horizontal bridges.",
            "Freezes extruded bridges quickly to reduce mid-span droop.",
            "Excessive cooling on ASA/PETG bridges can hurt adhesion to the anchors."
        ),
        "Brim" => help!(
            "Toggles a first-layer adhesion skirt attached tightly to the part base.",
            "Stops corner lifting and helps thin towers stay planted on the bed.",
            "Requires trimming around the base after the print cools."
        ),
        "Brim width" => help!(
            "Total outward width in mm of the attached first-layer brim.",
            "Wider brims hold large warp-prone parts down more firmly.",
            "Consumes extra bed margin and takes longer to remove cleanly."
        ),
        "Build plate only" => help!(
            "Restricts tree supports to stand only on the build plate, never on top of the model.",
            "Leaves top surfaces untouched with zero support scars on the part itself.",
            "Overhangs hidden deep inside cavities above lower geometry may lose support."
        ),
        "CPAP overhang fan boost" => help!(
            "Spikes cooling blower output specifically on steep overhang moves.",
            "Stops upward curling on steep overhangs with high-pressure airflow.",
            "Adds blower noise and rapid fan transitions; can reduce layer bond on warp-prone plastics."
        ),
        "Disable fan for first N layers" => help!(
            "Keeps part cooling off for the first N layers from layer 0.",
            "Maximizes bed adhesion and prevents warping on early layers.",
            "Too many fan-off layers soften tight bridges/overhangs right above the bed."
        ),
        "Elephant-foot compensation" => help!(
            "Insets the layer-0 outer wall and expands holes slightly in mm to offset first-layer squish.",
            "Keeps bottom edges flush so mating parts slide together without trimming.",
            "Excessive compensation shrinks thin first-layer ribs or detaches tiny pins."
        ),
        "XY hole compensation" => help!(
            "Moves every hole boundary in or out by this many millimetres on all layers.",
            "Positive values enlarge holes for bolts and press fits; negative values tighten them.",
            "Large offsets can merge close holes or thin the walls around them."
        ),
        "XY contour compensation" => help!(
            "Moves every outer contour in or out by this many millimetres on all layers.",
            "Positive values enlarge the outside for clearance fits; negative values shrink it.",
            "Large offsets can erase thin walls or change how parts pack on the plate."
        ),
        "Emit Marlin Linear Advance (M900)" => help!(
            "Writes Marlin M900 K pressure-compensation commands into the G-code.",
            "Sharpens corners and eliminates corner bulge on Marlin printers.",
            "Must stay off on Klipper printers (which use SET_PRESSURE_ADVANCE instead)."
        ),
        "Emit mesh command in G-code" => help!(
            "Inserts BED_MESH_CALIBRATE / G29 directly after the printer start macro.",
            "Ensures adaptive meshing runs cleanly for the exact print area.",
            "Causes redundant double-probing if your START_PRINT macro already runs a mesh."
        ),
        "Enable G2/G3 arc fitting" => help!(
            "Replaces short collinear curve segments with true G2/G3 arc moves.",
            "Produces smoother curves, smaller G-code files, and lighter planner load on deltas.",
            "Tiny curves (< min radius) stay linear; firmware must have [gcode_arcs] enabled."
        ),
        "External perimeters" => help!(
            "Print speed in mm/s for the visible outermost wall loop.",
            "Slower speeds give uniform gloss, crisp corners, and tighter dimensional tolerance.",
            "Because outer walls often dominate total extrusion length, low values heavily extend print time."
        ),
        "Extra perimeters on overhangs" => help!(
            "Adds extra inner wall passes beneath steep overhanging walls.",
            "Gives rising outer walls more neighboring plastic to anchor onto without full supports.",
            "Increases material usage and slows down curved overhang layers."
        ),
        "Extrusion width" => help!(
            "Nominal extruded line width in mm (typically 105% to 120% of nozzle diameter).",
            "Wider lines boost strength and bridge stability; narrower capture finer XY text/details.",
            "Too wide lowers flow headroom; too thin under-squishes against the nozzle flat."
        ),
        "Fan lead time" => help!(
            "Milliseconds before an overhang or bridge when the blower begins spinning up.",
            "Offsets CPAP turbine spin-up lag so airflow arrives right on the overhang.",
            "Too early cools adjacent non-overhang lines."
        ),
        "Fill density" | "Infill" => help!(
            "Percentage of internal part volume filled with sparse lattice structure.",
            "Higher density raises stiffness, crush strength, and top-skin flatness.",
            "Prints slower and burns more filament; past ~25%, extra walls usually add more strength."
        ),
        "First layer" => help!(
            "Maximum print speed in mm/s on layer 0 across walls, fill, and support feet.",
            "Slower layer-0 motion dramatically improves first-layer squish and bed adhesion.",
            "Slows down large flat parts on layer 0 proportionally."
        ),
        "First layer Z offset" => help!(
            "Software Z-height offset in mm added to all layers (0 uses exact probed bed height).",
            "Useful when a filament (like TPU) needs a tiny intentional squish or lift.",
            "Positive offsets weaken PETG/PLA bed adhesion; prefer Z-probe babystepping over software Z offsets."
        ),
        "First layer bed (°C)" => help!(
            "Heated bed temperature in C for layer 0.",
            "Boosts initial tackiness on layer 0 before stepping down for dimensional stability.",
            "Large drops from layer 0 to layer 1 can induce warping tension on huge flat bases."
        ),
        "First layer extrusion width" => help!(
            "Bead width in mm printed on layer 0.",
            "Slightly wider beads press harder onto the build plate to lock down edges.",
            "Too wide reduces fine layer-0 detail and causes ridges that scratch the nozzle."
        ),
        "First layer flow ratio" => help!(
            "Extrusion multiplier applied only to layer 0 (e.g., 1.05 = 105% flow).",
            "Fills micro-gaps between bottom lines and strengthens first-layer bed grip.",
            "Too high creates over-extruded ridges on large flat fills that catch the nozzle."
        ),
        "First layer height" => help!(
            "Slice thickness in mm of layer 0.",
            "Thicker first layers (0.20-0.28 mm) forgive minor bed mesh error and stick reliably.",
            "Very thick layer 0 (>70% nozzle diameter) loses squish pressure."
        ),
        "First layer nozzle (°C)" => help!(
            "Hotend temperature in C during layer 0.",
            "Extra heat improves melt bonding onto the build surface.",
            "Too hot encourages stringing and ooze during initial travel and purge."
        ),
        "Flow ratio" => help!(
            "Global extrusion multiplier applied to every feature in the print.",
            "Compensates precisely for filament diameter variance or extruder calibration.",
            "Wrong values overfill top skins (ridges) or leave gaps between walls and infill."
        ),
        "Full fan speed at layer" => help!(
            "Layer index where cooling reaches its target operating speed.",
            "Smoothly transitions cooling to prevent thermal shock near the build plate.",
            "Ramping too slowly softens early overhangs; too quickly hurts adhesion."
        ),
        "Gantry clearance (0 = not set)" => help!(
            "Measured vertical space in mm under the gantry/effector at bed height.",
            "Enables safe sequential (one-part-at-a-time) printing without head crashes.",
            "An overestimate risks colliding into previously printed tall objects."
        ),
        "Generate organic tree supports" | "Tree supports" => help!(
            "Generates hollow, branching organic trees under overhangs steeper than the threshold angle.",
            "Reaches around geometry with far less material and faster removal than block supports.",
            "Adds material/time and can leave faint interface scars on supported undersides."
        ),
        "Graduated overhang slowdown" => help!(
            "Progressively reduces speed as perimeter overhang exposure increases.",
            "Prevents curling on steep overhangs without slowing vertical walls.",
            "Slows down complex curved models with frequent partial overhangs."
        ),
        "Hotend max flow" => help!(
            "Maximum volumetric melt rate in mm3/s your hotend hardware can sustain cleanly.",
            "Protects every print from under-extrusion and extruder clicking at high speed.",
            "Setting too conservatively caps high-speed infill and perimeters unnecessarily."
        ),
        "Infill / perimeter overlap" => help!(
            "Percentage of line width that infill lines penetrate into the inner wall.",
            "Prevents visible gaps where infill meets perimeters.",
            "Too high (>35%) pushes bumps outward through thin outer walls."
        ),
        "Iron top surfaces (low flow)" => help!(
            "Runs a tight, low-flow pass over flat top skins with the hot nozzle tip.",
            "Produces near-injection-molded smooth top surfaces.",
            "Adds substantial print time on wide tops and risks nozzle scarring on stringy PETG."
        ),
        "Layer height" => help!(
            "Vertical thickness in mm of standard layers above layer 0.",
            "Smaller values hide layer lines; larger values slash print time and boost Z strength.",
            "Thinner layers multiply print time; thicker layers (>75% nozzle) weaken inter-layer weld."
        ),
        "Leadscrew step" => help!(
            "Full-step Z increment in mm (e.g., 0.04 mm) on leadscrew printers.",
            "Eliminates Z-banding from microstep interpolation error on Cartesian leadscrews.",
            "Do not use on deltas (where Z motion splits across all three belt towers)."
        ),
        "Linear Advance K" => help!(
            "Marlin M900 K factor compensating for filament springiness at accelerations.",
            "Produces crisp corners without extruder oozing on Marlin printers.",
            "Filament-dependent; wrong K causes blobs or hollowed corners."
        ),
        "Max XY velocity" => help!(
            "Hardware XY speed ceiling in mm/s enforced for moves on this printer.",
            "Keeps travel and rapid moves inside stepper torque limits.",
            "Unreasonably low caps restrict travel moves and inflate print time."
        ),
        "Max Z velocity" => help!(
            "Hardware Z-axis speed ceiling in mm/s for layer steps and Z-hops.",
            "Keeps Z lifts fast and crisp on deltas and ballscrew machines.",
            "Too high on threaded leadscrews can skip Z steps."
        ),
        "Max acceleration" => help!(
            "Peak XY acceleration limit in mm/s2 emitted into the print.",
            "Higher acceleration reaches target print speeds faster and sharpens short moves.",
            "Beyond mechanical rigidity, high acceleration adds ringing/ghosting."
        ),
        "Max adaptive layer height" => help!(
            "Thickest slice height in mm that Adaptive layer height may use on vertical walls.",
            "Speeds up tall vertical sections while preserving detail on curved tops.",
            "Too thick weakens layer bonding or reduces horizontal surface quality."
        ),
        "Max branch lean drift" => help!(
            "Maximum horizontal reach in mm a tree branch may lean from its tip to meet a trunk.",
            "Larger drift lets spread-out branches merge into fewer, stouter trunks.",
            "Very large drift values increase steepness and make deep branches lean farther."
        ),
        "Max fan speed" => help!(
            "Upper cooling fan percentage allowed on normal layers and fast overhangs.",
            "Improves bridging and steep overhang detail.",
            "High cooling in PETG/ASA weakens layer-to-layer strength and invites warping."
        ),
        "Max power cap" => help!(
            "Hardware throttle ceiling applied across all fan commands (important for CPAP turbines).",
            "Prevents overpowered blowers from blasting parts off the bed or over-cooling heaters.",
            "Too low reduces maximum overhang/bridge cooling capacity."
        ),
        "Max print speed" => help!(
            "Global speed ceiling in mm/s across all extruding features.",
            "Simple safety clamp across every speed slider at once.",
            "If left below infill/perimeter sliders, it silently bottlenecks the whole print."
        ),
        "Max volumetric flow" => help!(
            "Filament-specific melt rate ceiling in mm3/s (effective limit is min of hotend and filament).",
            "Automatically slows thick or fast extrusions so filament never under-extrudes.",
            "Setting artificially low caps speed even on simple infill."
        ),
        "Min adaptive layer height" => help!(
            "Thinnest slice height in mm that Adaptive layer height may drop down to.",
            "Resolves very shallow curves and domes with minimal stair-stepping.",
            "Low values (e.g., 0.08 mm) dramatically spike layer count and print duration."
        ),
        "Min fan speed" => help!(
            "Baseline cooling fan percentage during normal printing layers.",
            "Provides steady cooling for clean PLA walls and small details.",
            "Non-zero baseline fan weakens layer adhesion in PETG and ASA."
        ),
        "Min layer time (0 = off)" => help!(
            "Minimum seconds a layer must take before advancing; faster layers slow down.",
            "Stops tiny spires and pins from melting into blobs.",
            "Can over-slow small details and leave shiny/matte bands between layers."
        ),
        "Min overhang area (0 = all)" => help!(
            "Minimum overhang patch area in mm2 required before generating tree supports.",
            "Ignores tiny harmless lips and chamfers that print fine unsupported.",
            "Too large can skip genuine small overhanging pins."
        ),
        "Min slowdown speed" => help!(
            "Lowest print speed in mm/s that Min layer time cooling is permitted to slow down to.",
            "Prevents nozzle stalling and heat-soak cooking on tiny spires.",
            "Too high reduces cooling dwell time on very small layers."
        ),
        "Min spin floor" => help!(
            "Minimum non-zero blower percentage needed to keep ESC/CPAP turbines spinning.",
            "Prevents CPAP turbines from stalling on low-cooling commands.",
            "Higher floors raise baseline airflow even when minimal cooling is requested."
        ),
        "Minimum travel for retract" => help!(
            "Shortest travel distance in mm that triggers a filament retraction.",
            "Skips redundant retractions on tiny hops, reducing filament grinding.",
            "Too high lets filament string across short gaps."
        ),
        "Nozzle diameter" => help!(
            "Physical nozzle orifice diameter in mm (must match installed hardware).",
            "Sets safe bounds for extrusion width and layer height validation.",
            "Mismatching hardware size causes bad line spacing and extrusion flow."
        ),
        "Filament diameter" => help!(
            "Diameter of the filament stock fed to the extruder (1.75 mm or 2.85 mm).",
            "Sets the E-axis conversion so extrusion volume matches the real spool.",
            "A wrong value over- or under-extrudes every move and skews flow limits."
        ),
        "Bed width" => help!(
            "Printable X size of a rectangular bed in mm, measured from X=0.",
            "Keeps parts, skirts, and supports inside the real bed and placement bounds.",
            "Too large lets a part be placed where the nozzle cannot reach; too small wastes bed space."
        ),
        "Bed depth" => help!(
            "Printable Y size of a rectangular bed in mm, measured from Y=0.",
            "Keeps parts, skirts, and supports inside the real bed and placement bounds.",
            "Too large lets a part be placed where the nozzle cannot reach; too small wastes bed space."
        ),
        "Bed radius" => help!(
            "Printable radius of a delta bed in mm around its centre.",
            "Keeps parts inside the circular printable area of a delta printer.",
            "A radius larger than the delta tower radius is rejected when the profile loads."
        ),
        "Build height" => help!(
            "Maximum printable Z height in mm.",
            "Clamps parking moves and rejects models that are taller than the machine.",
            "Too high can collide with the gantry or exceed the Z endstop; too low rejects valid tall prints."
        ),
        "Start G-code" => help!(
            "G-code emitted once before the first layer: homing, heating, and priming.",
            "Lets you match the printer's own start macro and placeholders for bed, nozzle, machine, material, and safe Z.",
            "Invalid commands or unverified macros can crash the nozzle or skip heating; start and end must not be empty."
        ),
        "End G-code" => help!(
            "G-code emitted once after the last layer: retract, lift, park, and cool down.",
            "Lets you call your printer's shutdown or filament-unload macro.",
            "Missing cool-down or an unsafe move can leave the hotend hot or crash the head."
        ),
        "Pause G-code" => help!(
            "Optional custom macro used for a layer pause marker; empty uses PAUSE on Klipper or M0 on Marlin.",
            "Lets you trigger your own filament-change or parking macro on pause layers.",
            "A macro that does not return safely leaves the next layer at the wrong height or position."
        ),
        "Filament change G-code" => help!(
            "Optional custom macro used for a layer filament-change marker; empty uses PAUSE on Klipper or M600 on Marlin.",
            "Lets you call a color-change or multi-material macro on the exact marker layer.",
            "A macro that does not purge, resume, and restore absolute XYZ can ruin the rest of the print."
        ),
        "Nozzle temperature (°C)" => help!(
            "Steady hotend print temperature in C from layer 1 onward.",
            "Hotter melts stronger between layers; cooler strings less and overhangs sharper.",
            "Too hot degrades/burns polymer or strings heavily; too cool delaminates."
        ),
        "Only retract when crossing perimeters" => help!(
            "Skips retractions during travels that stay wholly inside the part interior.",
            "Saves print time and prevents chewing filament inside infill.",
            "Internal infill strings slightly more (hidden inside the finished part)."
        ),
        "Overhang 10-25% speed" => help!(
            "Print speed in mm/s for mild overhangs (10-25% exposed width).",
            "Gently slows mild ledges without hurting cycle time.",
            "Slows slight chamfers unnecessarily if set too low."
        ),
        "Overhang 25-50% speed" => help!(
            "Print speed in mm/s for moderate overhangs (25-50% exposed width).",
            "Gives filament extra cooling time before sagging.",
            "Adds time on models with extended chamfered walls."
        ),
        "Overhang 50-75% speed" => help!(
            "Print speed in mm/s for steep overhangs (50-75% exposed width).",
            "Helps unsupported curves solidify cleanly.",
            "Prolonged nozzle contact can radiate heat if speed drops too far."
        ),
        "Overhang 75%+ speed" => help!(
            "Print speed in mm/s for near-horizontal overhangs (>75% exposed).",
            "Maximizes survival on unsupported severe lips.",
            "Very low speeds require good part cooling or plastic sags behind the nozzle."
        ),
        "Overhang angle threshold" => help!(
            "Degrees measured from horizontal below which overhangs require support.",
            "Lower threshold supports only severe overhangs; higher supports gentler slopes too.",
            "Setting too high covers self-supporting 45-55 degree slopes in unnecessary supports."
        ),
        "Overhang boost" => help!(
            "Target blower percentage spiked during overhangs and bridges when boost is enabled.",
            "Locks curled edges down rapidly.",
            "In PETG/ASA, sudden 100% blasts can weaken local layer fusion."
        ),
        "Override retraction distance" => help!(
            "Uses a filament-specific retraction length instead of scaling machine baseline.",
            "Ideal for TPU or brittle filaments needing tiny dedicated retractions.",
            "Overrides machine hardware calibration if you switch extruders later."
        ),
        "PA smooth time (Klipper)" => help!(
            "Klipper pressure_advance_smooth_time in seconds.",
            "Higher values quiet extruder jerks; lower values give crisper corners.",
            "Too large smears PA transitions; too small makes high-PA motors buzz."
        ),
        "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)" => help!(
            "Switches acceleration separately for outer walls, inner walls, infill, and travels.",
            "Keeps outer surfaces ripple-free while letting infill accelerate hard.",
            "Emits extra acceleration commands on role transitions."
        ),
        "Outer wall accel" => help!(
            "XY acceleration in mm/s2 used on visible outer perimeter loops.",
            "Lowering cuts ringing/ghosting and improves surface finish.",
            "Lower values noticeably lengthen print time on detailed curves."
        ),
        "Inner wall accel" => help!(
            "XY acceleration in mm/s2 used on interior wall loops.",
            "Faster than outer walls while maintaining accurate hole geometry.",
            "Very high values can shake the frame slightly on infill/wall corners."
        ),
        "Infill accel" => help!(
            "XY acceleration in mm/s2 used on sparse/solid infill and supports.",
            "High acceleration slashes turn-around time across dense infill.",
            "Too aggressive risks layer shifts or noisy infill vibration."
        ),
        "First layer accel" => help!(
            "XY acceleration in mm/s2 used on layer 0.",
            "Gentle starts prevent ripping delicate first-layer lines off the bed.",
            "Slows dense first-layer zigzags if set very low."
        ),
        "Overhang accel" => help!(
            "XY acceleration in mm/s2 used on overhanging outer walls.",
            "Smooth acceleration keeps delicate unsupported edges from vibrating off line.",
            "Low values slow down curved overhangs."
        ),
        "Perimeters" => help!(
            "Print speed in mm/s for inner walls and organic tree-support trunks.",
            "Faster speeds noticeably cut print times since inner loops and supports run at this feedrate.",
            "Exceeding mechanical/melt capability softens corner accuracy."
        ),
        "Perimeters (walls)" => help!(
            "Number of solid perimeter loops forming the outer shell of the part.",
            "More walls increase structural strength, stiffness, and screw-boss hold far better than infill.",
            "Adds material and print time on every layer."
        ),
        "Print one object at a time" => help!(
            "Sequential printing: completes each part before starting the next (requires gantry clearance).",
            "Virtually eliminates cross-part stringing and limits failed-print waste.",
            "Incompatible with supports and cuts total parts that can fit on one plate."
        ),
        "Quantize Z to leadscrew step" => help!(
            "Snaps layer Z heights to exact full-step multiples of the Z leadscrew.",
            "Prevents subtle horizontal Z-banding from microstep non-linearity.",
            "Only helps leadscrew Z axes; rounds exact layer height slightly."
        ),
        "Retract speed" => help!(
            "Speed in mm/s at which filament retracts and primes.",
            "Faster retracts snap stringing cleanly before nozzle travel begins.",
            "Too fast grinds soft filaments (TPU) or loses steps on geared extruders."
        ),
        "Retraction multiplier" => help!(
            "Scales the printer baseline retraction distance for this material.",
            "Lets one filament retract slightly more (PETG) or less (TPU) without editing machine profiles.",
            "Stacks multiplicatively on base retraction — check effective mm in the G-code header."
        ),
        "Retraction override" => help!(
            "Exact retraction distance in mm used when Override retraction distance is checked.",
            "Gives full manual control per filament.",
            "Ignores future machine extruder baseline changes."
        ),
        "Reverse odd-layer overhang walls" => help!(
            "Alternates wall printing direction on odd layers along overhanging segments.",
            "Balances directional drag so curled overhang edges do not spiral worse each layer.",
            "Changes seam exit direction slightly between odd and even layers."
        ),
        "Scarf length" => help!(
            "Horizontal distance in mm over which a scarf seam blends start and end.",
            "Longer scarves hide the seam bump across curved walls better.",
            "Too long can look smeared across flat planar faces."
        ),
        "Scarf seams (experimental)" => help!(
            "Blends perimeter seams along a tapered Z/extrusion ramp instead of an abrupt butt joint.",
            "Hides vertical Z-seam lines on cylindrical and organic prints.",
            "Experimental: depends strongly on tuned PA/flow and can mark flat sharp corners."
        ),
        "Scarf steps" => help!(
            "Number of subdivisions along each scarf seam ramp.",
            "More steps create smoother extrusion tapering.",
            "Slightly increases G-code move count on outer loops."
        ),
        "Skirt distance" => help!(
            "Clearance in mm between the priming skirt loop and the model/brim.",
            "Gives easy peeling margin while still priming inside your adaptive mesh.",
            "Huge distances push skirt outside small plates."
        ),
        "Skirt loops" => help!(
            "Number of detached perimeter loops printed on layer 0 before the part.",
            "Stabilizes nozzle pressure cleanly and lets you check bed leveling live.",
            "Extra loops consume small extra first-layer time and filament (skipped when brim is active)."
        ),
        "Small perimeter radius (0 = off)" => help!(
            "Radius threshold in mm below which holes and pins switch to Small perimeter speed.",
            "Keeps bolt holes round and true to size.",
            "Too large unnecessarily slows normal part contours."
        ),
        "Small perimeter speed" => help!(
            "Reduced print speed in mm/s applied to tiny holes and pins.",
            "Prevents corner drag from pulling small holes undersized.",
            "Slows down perforated brackets with dozens of small holes."
        ),
        "Solid infill" => help!(
            "Print speed in mm/s for top/bottom solid skins and dense support contact roofs.",
            "Moderate speeds lay smooth, gap-free top and bottom skins; raising it speeds up wide flat bases.",
            "Setting very low (e.g., 20 mm/s) makes Layers 0-5 crawl on broad parts."
        ),
        "Sparse infill" => help!(
            "Print speed in mm/s for internal infill patterns.",
            "High speeds recover major print time since visual cosmetics do not apply inside.",
            "Exceeding hotend melt flow makes internal infill weak and stringy."
        ),
        "Spiral hop radius" => help!(
            "Radius in mm of the helical corkscrew Z-hop lift.",
            "Shears viscous PETG/TPU wisps cleanly at seam exits.",
            "Adds a small extra wipe move before each travel."
        ),
        "Support Z contact gap" => help!(
            "Vertical air gap in mm left between support roof and supported overhang.",
            "Larger gaps peel off much more cleanly; smaller gaps print cleaner underside surfaces.",
            "Too small fuses supports permanently; too large lets undersides droop."
        ),
        "Support interface layers" => help!(
            "Number of dense support roof layers printed immediately below the overhang.",
            "Creates a crisp landing pad so undersides look much flatter.",
            "Too many dense layers stiffness-lock tight pockets and take longer to pick out."
        ),
        "Support interface spacing" => help!(
            "Line pitch in mm on support interface roof paths.",
            "Tighter spacing holds overhangs flatter; wider spacing breaks away more easily.",
            "Tight spacing in sticky PETG risks fusing the roof to the part."
        ),
        "Top solid layers" => help!(
            "Number of solid infill layers covering sparse infill at top surfaces.",
            "Prevents pillowing and pinholes over sparse infill.",
            "Excessive top layers waste filament and add slow top-skin passes."
        ),
        "Travel speed" => help!(
            "Non-extruding rapid move speed in mm/s between print segments.",
            "Fast travels cut oozing time and total print duration.",
            "Too high on weak frames risks skipped steps or knocking tall thin supports."
        ),
        "Trunk diameter" => help!(
            "Target base diameter in mm of merged organic tree support trunks.",
            "Wider trunks print stiffer, resist nozzle knocks on tall PETG parts, and adhere better.",
            "Very large trunks use more filament and need wider clearance around tight cavities."
        ),
        "Wake printer on upload" => help!(
            "Toggles smart power device / printer wake before uploading sliced G-code.",
            "Automates powering up the printer directly from your desk.",
            "Powers on the machine whenever you hit Send if left unattended."
        ),
        "XY model clearance" => help!(
            "Minimum horizontal gap in mm kept between tree support walls and vertical part faces.",
            "Stops growing trunks from scarring or fusing into side walls.",
            "Larger gaps may prevent thick trunks from squeezing through tight slots."
        ),
        "Z-hop height" => help!(
            "Vertical lift distance in mm during travel moves.",
            "Prevents the nozzle from clipping curled edges or knocking tall organic supports.",
            "Increases travel time slightly and adds stringing if retraction/wipe is weak."
        ),
        "ps-wall-ordering" => help!(
            "Order perimeter loops print: inner-to-outer vs outer-to-inner.",
            "Inner-to-outer grips overhangs better; outer-to-inner gives crispest external dimensions.",
            "Outer-to-inner can droop on steep overhangs with nothing inside to grab."
        ),
        "ps-perimeter-engine" => help!(
            "Wall generator: Classic (fixed line widths) vs Arachne (variable widths).",
            "Arachne fills thin ribs and tapered tips smoothly with zero gaps or zigzags.",
            "Arachne extrusion flow varies continuously, making seam/PA tuning slightly subtler."
        ),
        "ps-seam-pos" => help!(
            "Controls where each perimeter loop starts and stops around the part.",
            "Aligned hides seams neatly in one line; Rear tucks them out of sight; Nearest is fastest.",
            "Nearest scatters small seam dots across curved surfaces; Aligned creates one visible crease."
        ),
        "ps-infill-pattern" => help!(
            "Internal sparse fill geometry (Grid, Gyroid, Cross-Hatch, Rectilinear, Lightning, etc.).",
            "Grid/Rectilinear are fast; Gyroid is isotropic and warp-gentle; Lightning minimizes material/time.",
            "Grid self-crossings can rub PETG nozzles; Lightning adds almost no internal part strength."
        ),
        "fl-polymer" => help!(
            "Polymer family (PLA, PETG, ABS/ASA, TPU) driving melt model and calibration defaults.",
            "Auto-selects safe calibration windows for temperature, cooling, and retraction.",
            "Wrong polymer selection skews volumetric flow estimates and cooling guidance."
        ),
        "pr-zhop-type" => help!(
            "Motion path used for travel Z lifts (Normal vertical, Slope ramp, or Spiral corkscrew).",
            "Spiral shears filament wisps cleanly; Slope blends lift smoothly; Normal maximizes instant clearance.",
            "Spiral/Slope can clip adjacent close walls if radius exceeds tight XY gaps."
        ),
        "pr-probe-type" => help!(
            "Bed leveling sensor type (Eddy, BLTouch, inductive, manual, etc.).",
            "Matches mesh behavior and G-code priming to your probe hardware.",
            "Mismatched probe settings won't match your Klipper/Marlin bed mesh expectations."
        ),
        _ => return None,
    };
    Some(entry)
}

/// Renders a dark/light-readable tooltip card showing summary, + Pros, and - Cons.
pub(super) fn render_help_tooltip(ui: &mut egui::Ui, title: &str, help: &SettingHelp) {
    let palette = UiPalette::from_visuals(ui.visuals());
    ui.set_max_width(330.0);
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(RichText::new(title).strong());
    ui.label(help.summary);
    ui.add_space(2.0);
    ui.label(RichText::new(format!("+ Pros: {}", help.pros)).color(palette.ok_text));
    ui.label(RichText::new(format!("- Cons: {}", help.cons)).color(palette.warn_text));
}

/// Compact `(?)` affordance that opens the Pros & Cons card on hover.
pub(super) fn help_badge(ui: &mut egui::Ui, key: &str, title: &str) {
    let Some(help) = setting_help(key) else {
        return;
    };
    let palette = UiPalette::from_visuals(ui.visuals());
    ui.add(
        egui::Label::new(RichText::new("(?)").small().color(palette.muted_text))
            .sense(egui::Sense::hover()),
    )
    .on_hover_ui(|ui| render_help_tooltip(ui, title, &help));
}

/// A float slider row with Pros & Cons hover help and `(?)` badge.
fn num(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
    suffix: &str,
) -> bool {
    ui.horizontal(|ui| {
        let mut resp = ui.add(
            egui::Slider::new(value, range)
                .fixed_decimals(decimals)
                .suffix(suffix)
                .text(label),
        );
        if let Some(help) = setting_help(label) {
            resp = resp.on_hover_ui(|ui| render_help_tooltip(ui, label, &help));
            help_badge(ui, label, label);
        }
        resp.changed()
    })
    .inner
}

/// A multiline monospace G-code editor row with search filtering and hover help.
fn gcode_editor(
    ui: &mut egui::Ui,
    search: &SettingsSearch,
    label: &str,
    value: &mut String,
) -> bool {
    if !search.row_hit(label) {
        return false;
    }
    let help = setting_help(label);
    ui.horizontal(|ui| {
        let mut resp = ui.label(RichText::new(label).strong());
        if let Some(help) = help {
            resp = resp.on_hover_ui(|ui| render_help_tooltip(ui, label, &help));
            help_badge(ui, label, label);
        }
        let _ = resp;
    });
    ui.add(
        egui::TextEdit::multiline(value)
            .desired_rows(6)
            .desired_width(f32::INFINITY)
            .font(egui::TextStyle::Monospace),
    )
    .changed()
}

/// A whole-number slider row with Pros & Cons hover help and `(?)` badge.
fn count(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) -> bool {
    ui.horizontal(|ui| {
        let mut resp = ui.add(egui::Slider::new(value, range).text(label));
        if let Some(help) = setting_help(label) {
            resp = resp.on_hover_ui(|ui| render_help_tooltip(ui, label, &help));
            help_badge(ui, label, label);
        }
        resp.changed()
    })
    .inner
}

/// A checkbox row with Pros & Cons hover help and `(?)` badge.
fn check(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    ui.horizontal(|ui| {
        let mut resp = ui.checkbox(value, label);
        if let Some(help) = setting_help(label) {
            resp = resp.on_hover_ui(|ui| render_help_tooltip(ui, label, &help));
            help_badge(ui, label, label);
        }
        resp.changed()
    })
    .inner
}

/// A combo box row over `(stored value, shown label)` pairs with Pros & Cons help.
fn choice(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[(&str, &str)]) -> bool {
    let selected = options
        .iter()
        .find(|(key, _)| key == value)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| value.clone());
    let previous = value.clone();
    let inner = egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (key, label) in options {
                ui.selectable_value(value, key.to_string(), *label);
            }
        });
    if let Some(help) = setting_help(id) {
        let title = match id {
            "ps-wall-ordering" => "Wall order",
            "ps-perimeter-engine" => "Perimeter engine",
            "ps-seam-pos" => "Seam position",
            "ps-infill-pattern" => "Infill pattern",
            "fl-polymer" => "Polymer",
            "pr-zhop-type" => "Z-hop type",
            "pr-probe-type" => "Probe type",
            _ => id,
        };
        let _ = inner
            .response
            .on_hover_ui(|ui| render_help_tooltip(ui, title, &help));
        help_badge(ui, id, title);
    }
    *value != previous
}

impl SliceBearApp {
    pub(super) fn print_settings_page(&mut self, ctx: &egui::Context) {
        let base_profile = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| machine.profile.clone());
        let base_print = base_profile
            .as_ref()
            .map(|profile| PrintEdits::from_profile(profile, self.preset, &self.material_id));

        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Print Settings");
                let machine_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.machine_name(&self.machine_id).to_string())
                    .unwrap_or_else(|| self.machine_id.clone());
                ui.label(
                    RichText::new(format!("{machine_name}  |  {}", preset_label(self.preset)))
                        .color(palette.muted_text),
                );
                if self.print_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.mark_settings_stale();
                        self.set_notice(Notice::Info("Reverted print settings".to_string()));
                    }
                    let has_material_override = self
                        .catalog
                        .as_ref()
                        .and_then(|c| c.machine(&self.machine_id))
                        .is_some_and(|m| m.profile.print.materials.contains_key(&self.material_id));
                    if has_material_override {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!(
                                        "Save to {} override",
                                        self.material_id.to_uppercase()
                                    ))
                                    .strong()
                                    .color(Color32::WHITE),
                                )
                                .fill(palette.primary_fill),
                            )
                            .on_hover_text(format!(
                                "Save these settings only to [print.materials.{}] in {}.toml without altering base PLA defaults.",
                                self.material_id, self.machine_id
                            ))
                            .clicked()
                        {
                            match save_print_edits_to_material(
                                &self.config_dir,
                                &self.machine_id,
                                &self.material_id,
                                &self.print_edits,
                            ) {
                                Ok(()) => {
                                    self.reload_catalog();
                                    self.sync_edits_from_catalog();
                                    self.set_notice(Notice::Info(format!(
                                        "Saved {} override to {}.toml",
                                        self.material_id.to_uppercase(),
                                        self.machine_id
                                    )));
                                }
                                Err(error) => self.set_notice(Notice::Error(error)),
                            }
                        }
                        if ui
                            .button("Save to machine base")
                            .on_hover_text(format!(
                                "Overwrite global [print] and [speeds] (PLA/default base) in {}.toml.",
                                self.machine_id
                            ))
                            .clicked()
                        {
                            match save_print_edits_to_machine(
                                &self.config_dir,
                                &self.machine_id,
                                &self.print_edits,
                                self.adaptive,
                                self.supports,
                                &Stage5Settings {
                                    wall_ordering: &self.wall_ordering,
                                    perimeter_engine: &self.perimeter_engine,
                                    reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
                                    scarf_seams: self.scarf_seams,
                                    seam_position: &self.seam_position,
                                    scarf_length_mm: self.scarf_length_mm,
                                    scarf_steps: self.scarf_steps,
                                },
                            ) {
                                Ok(()) => {
                                    self.reload_catalog();
                                    self.sync_edits_from_catalog();
                                    self.set_notice(Notice::Info(format!(
                                        "Saved base print settings to {}.toml",
                                        self.machine_id
                                    )));
                                }
                                Err(error) => self.set_notice(Notice::Error(error)),
                            }
                        }
                    } else if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save to profile")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_print_edits_to_machine(
                            &self.config_dir,
                            &self.machine_id,
                            &self.print_edits,
                            self.adaptive,
                            self.supports,
                            &Stage5Settings {
                                wall_ordering: &self.wall_ordering,
                                perimeter_engine: &self.perimeter_engine,
                                reverse_on_odd_overhangs: self.reverse_on_odd_overhangs,
                                scarf_seams: self.scarf_seams,
                                seam_position: &self.seam_position,
                                scarf_length_mm: self.scarf_length_mm,
                                scarf_steps: self.scarf_steps,
                            },
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.set_notice(Notice::Info(format!(
                                    "Saved print settings to {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.label(
                RichText::new(format!(
                    "Saves to [print] and [speeds] in {}.toml. Preset blocks are not changed. Hover any setting or (?) for pros & cons.",
                    self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "print-settings");
            search.ui(ui, "print-settings");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Layers & Perimeters",
                        &[
                            "Layer height",
                            "Adaptive layer height",
                            "Perimeters (walls)",
                            "Top solid layers",
                            "Bottom solid layers",
                            "Wall order",
                            "Perimeter engine",
                            "Reverse odd-layer overhang walls",
                            "CPAP overhang fan boost",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Layer height",
                                num(
                                    ui,
                                    "Layer height",
                                    &mut self.print_edits.layer_height_mm,
                                    0.08..=0.32,
                                    3,
                                    " mm"
                                )
                            );
                            changed |= row!(
                                search,
                                "Adaptive layer height",
                                check(ui, "Adaptive layer height", &mut self.adaptive)
                            );
                            changed |= row!(
                                search,
                                "Perimeters (walls)",
                                count(
                                    ui,
                                    "Perimeters (walls)",
                                    &mut self.print_edits.perimeters,
                                    1..=8
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Top solid layers",
                                    count(
                                        ui,
                                        "Top solid layers",
                                        &mut self.print_edits.top_solid_layers,
                                        0..=24
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Bottom solid layers",
                                    count(
                                        ui,
                                        "Bottom solid layers",
                                        &mut self.print_edits.bottom_solid_layers,
                                        0..=24
                                    )
                                );
                                if search.hit("Wall order") {
                                    ui.horizontal(|ui| {
                                        ui.label("Wall order");
                                        changed |= choice(
                                            ui,
                                            "ps-wall-ordering",
                                            &mut self.wall_ordering,
                                            &[
                                                ("inner_outer", "Inner to outer"),
                                                ("outer_inner", "Outer to inner"),
                                                ("inner_outer_inner", "Inner, outer, middle walls"),
                                            ],
                                        );
                                    });
                                }
                                if search.hit("Perimeter engine") {
                                    ui.horizontal(|ui| {
                                        ui.label("Perimeter engine");
                                        changed |= choice(
                                            ui,
                                            "ps-perimeter-engine",
                                            &mut self.perimeter_engine,
                                            &[
                                                ("classic", "Classic"),
                                                ("arachne", "Arachne (variable thin walls)"),
                                            ],
                                        );
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Reverse odd-layer overhang walls",
                                    check(
                                        ui,
                                        "Reverse odd-layer overhang walls",
                                        &mut self.reverse_on_odd_overhangs
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "CPAP overhang fan boost",
                                    check(
                                        ui,
                                        "CPAP overhang fan boost",
                                        &mut self.print_edits.overhang_cooling
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Outer wall width (0 = auto)",
                                    num(
                                        ui,
                                        "Outer wall width (0 = auto)",
                                        &mut self.print_edits.outer_wall_width_mm,
                                        0.0..=2.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Inner wall width (0 = auto)",
                                    num(
                                        ui,
                                        "Inner wall width (0 = auto)",
                                        &mut self.print_edits.inner_wall_width_mm,
                                        0.0..=2.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Infill width (0 = auto)",
                                    num(
                                        ui,
                                        "Infill width (0 = auto)",
                                        &mut self.print_edits.infill_width_mm,
                                        0.0..=2.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Top surface width (0 = auto)",
                                    num(
                                        ui,
                                        "Top surface width (0 = auto)",
                                        &mut self.print_edits.top_surface_width_mm,
                                        0.0..=2.5,
                                        2,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.layer_height_mm = base.layer_height_mm;
                            self.print_edits.perimeters = base.perimeters;
                            self.print_edits.top_solid_layers = base.top_solid_layers;
                            self.print_edits.bottom_solid_layers = base.bottom_solid_layers;
                            self.print_edits.overhang_cooling = base.overhang_cooling;
                            self.print_edits.outer_wall_width_mm = base.outer_wall_width_mm;
                            self.print_edits.inner_wall_width_mm = base.inner_wall_width_mm;
                            self.print_edits.infill_width_mm = base.infill_width_mm;
                            self.print_edits.top_surface_width_mm = base.top_surface_width_mm;
                        }
                        if let Some(profile) = &base_profile {
                            self.adaptive = profile.print.adaptive_layer_height;
                            self.wall_ordering = profile.print.wall_ordering.clone();
                            self.perimeter_engine = profile.print.perimeter_engine.clone();
                            self.reverse_on_odd_overhangs = profile.print.reverse_on_odd_overhangs;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Infill",
                        &[
                            "Fill density",
                            "Infill pattern",
                            "Infill / perimeter overlap",
                            "Skirt loops",
                            "Skirt distance",
                            "Iron top surfaces",
                            "Fuzzy skin thickness",
                            "Fuzzy skin point distance",
                            "Fuzzy skin seed",
                            "Gradual infill steps",
                            "Gradual infill step height",
                            "Bridge flow ratio",
                            "Print one object at a time",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Fill density",
                                num(
                                    ui,
                                    "Fill density",
                                    &mut self.print_edits.infill_density_pct,
                                    0.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            if search.hit("Infill pattern") {
                                let previous = self.print_edits.infill_pattern;
                                ui.horizontal(|ui| {
                                    ui.label("Infill pattern");
                                    let inner = egui::ComboBox::from_id_salt("ps-infill-pattern")
                                        .selected_text(infill_pattern_label(previous))
                                        .show_ui(ui, |ui| {
                                            for pat in [
                                                slicebear_core::InfillPattern::Auto,
                                                slicebear_core::InfillPattern::Rectilinear,
                                                slicebear_core::InfillPattern::Grid,
                                                slicebear_core::InfillPattern::CrossHatch,
                                                slicebear_core::InfillPattern::Gyroid,
                                                slicebear_core::InfillPattern::AdaptiveCubic,
                                                slicebear_core::InfillPattern::Lightning,
                                            ] {
                                                ui.selectable_value(
                                                    &mut self.print_edits.infill_pattern,
                                                    pat,
                                                    infill_pattern_label(pat),
                                                );
                                            }
                                        });
                                    if let Some(help) = setting_help("ps-infill-pattern") {
                                        let _ = inner.response.on_hover_ui(|ui| {
                                            render_help_tooltip(ui, "Infill pattern", &help)
                                        });
                                        help_badge(ui, "ps-infill-pattern", "Infill pattern");
                                    }
                                });
                                if self.print_edits.infill_pattern != previous {
                                    changed = true;
                                }
                            }
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Infill / perimeter overlap",
                                    num(
                                        ui,
                                        "Infill / perimeter overlap",
                                        &mut self.print_edits.infill_overlap_pct,
                                        0.0..=50.0,
                                        0,
                                        "%"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Skirt loops",
                                    count(
                                        ui,
                                        "Skirt loops",
                                        &mut self.print_edits.skirt_loops,
                                        0..=10
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Skirt distance",
                                    num(
                                        ui,
                                        "Skirt distance",
                                        &mut self.print_edits.skirt_distance_mm,
                                        0.5..=25.0,
                                        1,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Brim style",
                                    choice(
                                        ui,
                                        "ps-brim-type",
                                        &mut self.print_edits.brim_type,
                                        &[("full", "Full brim"), ("mouse_ears", "Mouse ears")]
                                    )
                                );
                                if self.print_edits.brim_type == "mouse_ears" {
                                    changed |= row!(
                                        search,
                                        "Mouse ear radius",
                                        num(
                                            ui,
                                            "Mouse ear radius",
                                            &mut self.print_edits.mouse_ear_radius_mm,
                                            2.0..=25.0,
                                            1,
                                            " mm"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Draft shield",
                                    check(
                                        ui,
                                        "Draft shield (full-height windbreak wall)",
                                        &mut self.print_edits.draft_shield
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Iron top surfaces",
                                    check(
                                        ui,
                                        "Iron top surfaces (low flow)",
                                        &mut self.print_edits.ironing
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Fuzzy skin thickness",
                                    num(
                                        ui,
                                        "Fuzzy skin thickness (0 = off)",
                                        &mut self.print_edits.fuzzy_skin_thickness_mm,
                                        0.0..=1.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Fuzzy skin point distance",
                                    num(
                                        ui,
                                        "Fuzzy skin point distance",
                                        &mut self.print_edits.fuzzy_skin_point_dist_mm,
                                        0.1..=5.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Fuzzy skin seed",
                                    count(
                                        ui,
                                        "Fuzzy skin seed",
                                        &mut self.print_edits.fuzzy_skin_seed,
                                        0..=65535
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Gradual infill steps",
                                    count(
                                        ui,
                                        "Gradual infill steps (0 = off)",
                                        &mut self.print_edits.gradual_infill_steps,
                                        0..=8
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Gradual infill step height",
                                    num(
                                        ui,
                                        "Gradual infill step height",
                                        &mut self.print_edits.gradual_infill_step_height_mm,
                                        0.2..=20.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Bridge flow ratio",
                                    num(
                                        ui,
                                        "Bridge flow ratio",
                                        &mut self.print_edits.bridge_flow_ratio,
                                        0.5..=1.5,
                                        3,
                                        "x"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Print one object at a time",
                                    check(
                                        ui,
                                        "Print one object at a time",
                                        &mut self.print_edits.sequential
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.infill_density_pct = base.infill_density_pct;
                            self.print_edits.infill_pattern = base.infill_pattern;
                            self.print_edits.infill_overlap_pct = base.infill_overlap_pct;
                            self.print_edits.skirt_loops = base.skirt_loops;
                            self.print_edits.skirt_distance_mm = base.skirt_distance_mm;
                            self.print_edits.brim_type = base.brim_type.clone();
                            self.print_edits.mouse_ear_radius_mm = base.mouse_ear_radius_mm;
                            self.print_edits.draft_shield = base.draft_shield;
                            self.print_edits.ironing = base.ironing;
                            self.print_edits.fuzzy_skin_thickness_mm = base.fuzzy_skin_thickness_mm;
                            self.print_edits.fuzzy_skin_point_dist_mm =
                                base.fuzzy_skin_point_dist_mm;
                            self.print_edits.fuzzy_skin_seed = base.fuzzy_skin_seed;
                            self.print_edits.gradual_infill_steps = base.gradual_infill_steps;
                            self.print_edits.gradual_infill_step_height_mm =
                                base.gradual_infill_step_height_mm;
                            self.print_edits.bridge_flow_ratio = base.bridge_flow_ratio;
                            self.print_edits.sequential = base.sequential;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Tree Supports",
                        &[
                            "Generate organic tree supports",
                            "Overhang angle threshold",
                            "Branch spacing",
                            "Trunk diameter",
                            "Max branch lean drift",
                            "XY model clearance",
                            "Build plate only",
                            "Min overhang area",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Generate organic tree supports",
                                check(ui, "Generate supports", &mut self.supports)
                            );
                            changed |= row!(
                                search,
                                "Support style",
                                choice(
                                    ui,
                                    "ps-support-style",
                                    &mut self.print_edits.support_style,
                                    &[("tree", "Tree (organic)"), ("snug", "Snug (columns)")]
                                )
                            );
                            changed |= row!(
                                search,
                                "Overhang angle threshold",
                                num(
                                    ui,
                                    "Overhang angle threshold",
                                    &mut self.print_edits.critical_overhang_deg,
                                    10.0..=80.0,
                                    0,
                                    " °"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Branch spacing",
                                    num(
                                        ui,
                                        "Branch spacing",
                                        &mut self.print_edits.support_branch_spacing_mm,
                                        2.0..=15.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Trunk diameter",
                                    num(
                                        ui,
                                        "Trunk diameter",
                                        &mut self.print_edits.support_trunk_diameter_mm,
                                        2.0..=20.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max branch lean drift",
                                    num(
                                        ui,
                                        "Max branch lean drift",
                                        &mut self.print_edits.support_max_tip_drift_mm,
                                        0.0..=40.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "XY model clearance",
                                    num(
                                        ui,
                                        "XY model clearance",
                                        &mut self.print_edits.support_clearance_mm,
                                        0.1..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Build plate only",
                                    check(
                                        ui,
                                        "Build plate only",
                                        &mut self.print_edits.support_build_plate_only
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min overhang area",
                                    num(
                                        ui,
                                        "Min overhang area (0 = all)",
                                        &mut self.print_edits.support_min_overhang_area_mm2,
                                        0.0..=50.0,
                                        1,
                                        " mm²"
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.critical_overhang_deg = base.critical_overhang_deg;
                            self.print_edits.support_branch_spacing_mm =
                                base.support_branch_spacing_mm;
                            self.print_edits.support_trunk_diameter_mm =
                                base.support_trunk_diameter_mm;
                            self.print_edits.support_max_tip_drift_mm =
                                base.support_max_tip_drift_mm;
                            self.print_edits.support_clearance_mm = base.support_clearance_mm;
                            self.print_edits.support_build_plate_only =
                                base.support_build_plate_only;
                            self.print_edits.support_style = base.support_style.clone();
                            self.print_edits.support_min_overhang_area_mm2 =
                                base.support_min_overhang_area_mm2;
                        }
                        if let Some(profile) = &base_profile {
                            self.supports = profile.print.tree_supports;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Speeds",
                        &[
                            "Perimeters",
                            "External perimeters",
                            "Sparse infill",
                            "Solid infill",
                            "First layer",
                            "Small perimeter radius",
                            "Small perimeter speed",
                            "Graduated overhang slowdown",
                            "Overhang 10-25% speed",
                            "Overhang 25-50% speed",
                            "Overhang 50-75% speed",
                            "Overhang 75%+ speed",
                            "Elephant-foot compensation",
                            "Extra perimeters on overhangs",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            let perimeter = row!(
                                search,
                                "Perimeters",
                                num(
                                    ui,
                                    "Perimeters",
                                    &mut self.print_edits.perimeter_mm_s,
                                    10.0..=400.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            if perimeter {
                                if self.print_edits.external_perimeter_mm_s
                                    > self.print_edits.perimeter_mm_s
                                {
                                    self.print_edits.external_perimeter_mm_s =
                                        self.print_edits.perimeter_mm_s;
                                }
                                changed = true;
                            }
                            let max_external = self.print_edits.perimeter_mm_s.max(10.0);
                            changed |= row!(
                                search,
                                "External perimeters",
                                num(
                                    ui,
                                    "External perimeters",
                                    &mut self.print_edits.external_perimeter_mm_s,
                                    10.0..=max_external,
                                    0,
                                    " mm/s"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Sparse infill",
                                    num(
                                        ui,
                                        "Sparse infill",
                                        &mut self.print_edits.infill_mm_s,
                                        10.0..=500.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Solid infill",
                                    num(
                                        ui,
                                        "Solid infill",
                                        &mut self.print_edits.solid_infill_mm_s,
                                        10.0..=400.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer",
                                    num(
                                        ui,
                                        "First layer",
                                        &mut self.print_edits.first_layer_mm_s,
                                        5.0..=150.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Small perimeter radius",
                                    num(
                                        ui,
                                        "Small perimeter radius (0 = off)",
                                        &mut self.print_edits.small_perimeter_radius_mm,
                                        0.0..=20.0,
                                        1,
                                        " mm"
                                    )
                                );
                                if self.print_edits.small_perimeter_radius_mm > 0.0 {
                                    changed |= row!(
                                        search,
                                        "Small perimeter speed",
                                        num(
                                            ui,
                                            "Small perimeter speed",
                                            &mut self.print_edits.small_perimeter_mm_s,
                                            5.0..=120.0,
                                            0,
                                            " mm/s"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Graduated overhang slowdown",
                                    check(
                                        ui,
                                        "Graduated overhang slowdown",
                                        &mut self.print_edits.overhang_slowdown_enabled
                                    )
                                );
                                if self.print_edits.overhang_slowdown_enabled {
                                    for (label, value) in [
                                        (
                                            "Overhang 10-25% speed",
                                            &mut self.print_edits.overhang_10_pct_mm_s,
                                        ),
                                        (
                                            "Overhang 25-50% speed",
                                            &mut self.print_edits.overhang_25_pct_mm_s,
                                        ),
                                        (
                                            "Overhang 50-75% speed",
                                            &mut self.print_edits.overhang_50_pct_mm_s,
                                        ),
                                        (
                                            "Overhang 75%+ speed",
                                            &mut self.print_edits.overhang_75_pct_mm_s,
                                        ),
                                    ] {
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 5.0..=150.0, 0, " mm/s")
                                        );
                                    }
                                }
                                changed |= row!(
                                    search,
                                    "XY hole compensation",
                                    num(
                                        ui,
                                        "XY hole compensation",
                                        &mut self.print_edits.xy_hole_compensation_mm,
                                        -1.0..=1.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "XY contour compensation",
                                    num(
                                        ui,
                                        "XY contour compensation",
                                        &mut self.print_edits.xy_contour_compensation_mm,
                                        -1.0..=1.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Elephant-foot compensation",
                                    num(
                                        ui,
                                        "Elephant-foot compensation",
                                        &mut self.print_edits.elephant_foot_compensation_mm,
                                        0.0..=1.0,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Extra perimeters on overhangs",
                                    check(
                                        ui,
                                        "Extra perimeters on overhangs",
                                        &mut self.print_edits.extra_perimeters_on_overhangs
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.perimeter_mm_s = base.perimeter_mm_s;
                            self.print_edits.external_perimeter_mm_s = base.external_perimeter_mm_s;
                            self.print_edits.infill_mm_s = base.infill_mm_s;
                            self.print_edits.solid_infill_mm_s = base.solid_infill_mm_s;
                            self.print_edits.first_layer_mm_s = base.first_layer_mm_s;
                            self.print_edits.small_perimeter_radius_mm =
                                base.small_perimeter_radius_mm;
                            self.print_edits.small_perimeter_mm_s = base.small_perimeter_mm_s;
                            self.print_edits.overhang_slowdown_enabled =
                                base.overhang_slowdown_enabled;
                            self.print_edits.overhang_10_pct_mm_s = base.overhang_10_pct_mm_s;
                            self.print_edits.overhang_25_pct_mm_s = base.overhang_25_pct_mm_s;
                            self.print_edits.overhang_50_pct_mm_s = base.overhang_50_pct_mm_s;
                            self.print_edits.overhang_75_pct_mm_s = base.overhang_75_pct_mm_s;
                            self.print_edits.elephant_foot_compensation_mm =
                                base.elephant_foot_compensation_mm;
                            self.print_edits.xy_hole_compensation_mm =
                                base.xy_hole_compensation_mm;
                            self.print_edits.xy_contour_compensation_mm =
                                base.xy_contour_compensation_mm;
                            self.print_edits.extra_perimeters_on_overhangs =
                                base.extra_perimeters_on_overhangs;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Retraction",
                        &[
                            "Retract speed",
                            "Minimum travel for retract",
                            "Only retract when crossing perimeters",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Retract speed",
                                num(
                                    ui,
                                    "Retract speed",
                                    &mut self.print_edits.retract_speed_mm_s,
                                    5.0..=150.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            changed |= row!(
                                search,
                                "Minimum travel for retract",
                                num(
                                    ui,
                                    "Minimum travel for retract",
                                    &mut self.print_edits.retract_min_travel_mm,
                                    0.0..=10.0,
                                    1,
                                    " mm"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Only retract when crossing perimeters",
                                    check(
                                        ui,
                                        "Only retract when crossing perimeters",
                                        &mut self.print_edits.retract_on_crossing_only
                                    )
                                );
                            }
                        },
                    );

                    if reset {
                        if let Some(base) = &base_print {
                            self.print_edits.retract_speed_mm_s = base.retract_speed_mm_s;
                            self.print_edits.retract_min_travel_mm = base.retract_min_travel_mm;
                            self.print_edits.retract_on_crossing_only =
                                base.retract_on_crossing_only;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Seams & Plate",
                        &[
                            "Scarf seams",
                            "Seam position",
                            "Scarf length",
                            "Scarf steps",
                            "Auto-arrange part gap",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Scarf seams",
                                check(ui, "Scarf seams (experimental)", &mut self.scarf_seams)
                            );
                            if advanced {
                                if search.hit("Seam position") {
                                    ui.horizontal(|ui| {
                                        ui.label("Seam position");
                                        changed |= choice(
                                            ui,
                                            "ps-seam-pos",
                                            &mut self.seam_position,
                                            &[
                                                ("nearest", "Nearest nozzle position"),
                                                ("aligned", "Aligned between layers"),
                                                ("rear", "Rear"),
                                            ],
                                        );
                                    });
                                }
                                if self.scarf_seams {
                                    changed |= row!(
                                        search,
                                        "Scarf length",
                                        num(
                                            ui,
                                            "Scarf length",
                                            &mut self.scarf_length_mm,
                                            1.0..=30.0,
                                            1,
                                            " mm"
                                        )
                                    );
                                    changed |= row!(
                                        search,
                                        "Scarf steps",
                                        count(ui, "Scarf steps", &mut self.scarf_steps, 4..=64)
                                    );
                                }
                            }
                            if row!(
                                search,
                                "Auto-arrange part gap",
                                num(
                                    ui,
                                    "Auto-arrange part gap",
                                    &mut self.gap_mm,
                                    0.0..=20.0,
                                    1,
                                    " mm"
                                )
                            ) {
                                self.queue_repack(false);
                                changed = true;
                            }
                        },
                    );
                    if reset {
                        if let Some(profile) = &base_profile {
                            self.scarf_seams = profile.seam.enabled;
                            self.seam_position = profile.seam.position.clone();
                            self.scarf_length_mm = profile.seam.scarf_length_mm;
                            self.scarf_steps = profile.seam.scarf_steps;
                        }
                        changed = true;
                    }
                    ui.add_space(6.0);
                    self.draw_effective_tuning_inspector(ui, palette);
                });
            if changed {
                self.print_edits.dirty = true;
                self.print_edits.differs = true;
                self.mark_settings_stale();
            }
        });
    }

    pub(super) fn filaments_page(&mut self, ctx: &egui::Context) {
        let base_material = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.material(&self.material_id))
            .map(|material| FilamentEdits::from_material(material, &self.machine_id));

        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Filaments");
                let mat_name = self
                    .catalog
                    .as_ref()
                    .map(|c| c.material_name(&self.material_id).to_string())
                    .unwrap_or_else(|| self.material_id.clone());
                ui.label(
                    RichText::new(format!("{mat_name} (on {})", self.machine_id))
                        .color(palette.muted_text),
                );
                if self.filament_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted filament settings".to_string()));
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save filament")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_filament_edits(
                            &self.config_dir,
                            &self.material_id,
                            &self.machine_id,
                            &self.filament_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {} to materials.toml",
                                    self.material_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.label(
                RichText::new(format!(
                    "Saves to materials.toml for {} on {}. Hover any setting or (?) for pros & cons.",
                    self.material_id, self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "filaments");
            search.ui(ui, "filaments");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Temperatures & Flow",
                        &[
                            "Polymer",
                            "Nozzle temperature",
                            "Bed temperature",
                            "First layer nozzle",
                            "First layer bed",
                            "Max volumetric flow",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            // The polymer picks the melt model's thermal constants, so it is a
                            // basic row: a wrong value changes the flow and temperature model.
                            changed |= row!(search, "Polymer", {
                                ui.horizontal(|ui| {
                                    ui.label("Polymer");
                                    choice(
                                        ui,
                                        "fl-polymer",
                                        &mut self.filament_edits.polymer,
                                        &[
                                            ("pla", "PLA"),
                                            ("petg", "PETG"),
                                            ("abs_asa", "ABS / ASA"),
                                            ("tpu", "TPU"),
                                        ],
                                    )
                                })
                                .inner
                            });
                            changed |= row!(
                                search,
                                "Nozzle temperature",
                                count(
                                    ui,
                                    "Nozzle temperature (°C)",
                                    &mut self.filament_edits.nozzle_temp_c,
                                    160..=320
                                )
                            );
                            changed |= row!(
                                search,
                                "Bed temperature",
                                count(
                                    ui,
                                    "Bed temperature (°C)",
                                    &mut self.filament_edits.bed_temp_c,
                                    0..=130
                                )
                            );
                            for warning in config::polymer_temperature_warnings(
                                config::Polymer::from_label(&self.filament_edits.polymer),
                                self.filament_edits.nozzle_temp_c as f64,
                                self.filament_edits.bed_temp_c as f64,
                            ) {
                                ui.label(RichText::new(warning).color(palette.warn_text));
                            }
                            if advanced {
                                changed |= row!(
                                    search,
                                    "First layer nozzle",
                                    count(
                                        ui,
                                        "First layer nozzle (°C)",
                                        &mut self.filament_edits.first_layer_nozzle_temp_c,
                                        160..=320
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer bed",
                                    count(
                                        ui,
                                        "First layer bed (°C)",
                                        &mut self.filament_edits.first_layer_bed_temp_c,
                                        0..=130
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max volumetric flow",
                                    num(
                                        ui,
                                        "Max volumetric flow",
                                        &mut self.filament_edits.max_volumetric_flow_mm3_s,
                                        2.0..=45.0,
                                        1,
                                        " mm³/s"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.polymer = base.polymer.as_str().to_string();
                            self.filament_edits.nozzle_temp_c = base.nozzle_temp_c;
                            self.filament_edits.first_layer_nozzle_temp_c =
                                base.first_layer_nozzle_temp_c;
                            self.filament_edits.bed_temp_c = base.bed_temp_c;
                            self.filament_edits.first_layer_bed_temp_c =
                                base.first_layer_bed_temp_c;
                            self.filament_edits.max_volumetric_flow_mm3_s =
                                base.max_volumetric_flow_mm3_s;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Cooling",
                        &[
                            "Min fan speed",
                            "Max fan speed",
                            "Bridge fan speed",
                            "Disable fan for first N layers",
                            "Full fan speed at layer",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Min fan speed",
                                count(
                                    ui,
                                    "Min fan speed",
                                    &mut self.filament_edits.fan_min_pct,
                                    0..=100
                                )
                            );
                            changed |= row!(
                                search,
                                "Max fan speed",
                                count(
                                    ui,
                                    "Max fan speed",
                                    &mut self.filament_edits.fan_max_pct,
                                    0..=100
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Bridge fan speed",
                                    count(
                                        ui,
                                        "Bridge fan speed",
                                        &mut self.filament_edits.bridge_fan_pct,
                                        0..=100
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Disable fan for first N layers",
                                    count(
                                        ui,
                                        "Disable fan for first N layers",
                                        &mut self.filament_edits.disable_fan_first_layers,
                                        0..=10
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Full fan speed at layer",
                                    count(
                                        ui,
                                        "Full fan speed at layer",
                                        &mut self.filament_edits.full_fan_speed_layer,
                                        0..=20
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.fan_min_pct = base.fan_min_pct;
                            self.filament_edits.fan_max_pct = base.fan_max_pct;
                            self.filament_edits.bridge_fan_pct = base.bridge_fan_pct;
                            self.filament_edits.disable_fan_first_layers =
                                base.disable_fan_first_layers;
                            self.filament_edits.full_fan_speed_layer = base.full_fan_speed_layer;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Adhesion, Retraction & Support Interface",
                        &[
                            "Auto model brim",
                            "Flow ratio",
                            "First layer flow ratio",
                            "Retraction multiplier",
                            "Avoid crossing perimeters",
                            "First layer Z offset",
                            "Override retraction distance",
                            "Emit Marlin Linear Advance",
                            "Support Z contact gap",
                            "Support interface layers",
                            "Support interface spacing",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Auto model brim",
                                num(
                                    ui,
                                    "Auto model brim",
                                    &mut self.filament_edits.auto_brim_mm,
                                    0.0..=15.0,
                                    1,
                                    " mm"
                                )
                            );
                            changed |= row!(
                                search,
                                "Flow ratio",
                                num(
                                    ui,
                                    "Flow ratio",
                                    &mut self.filament_edits.flow_ratio,
                                    0.80..=1.20,
                                    3,
                                    ""
                                )
                            );
                            changed |= row!(
                                search,
                                "First layer flow ratio",
                                num(
                                    ui,
                                    "First layer flow ratio",
                                    &mut self.filament_edits.first_layer_flow_ratio,
                                    0.80..=1.20,
                                    3,
                                    ""
                                )
                            );
                            changed |= row!(
                                search,
                                "XY shrinkage compensation",
                                num(
                                    ui,
                                    "XY shrinkage compensation",
                                    &mut self.filament_edits.shrinkage_xy_pct,
                                    0.0..=5.0,
                                    2,
                                    "%"
                                )
                            );
                            changed |= row!(
                                search,
                                "Chamber target temp",
                                num(
                                    ui,
                                    "Chamber target temp",
                                    &mut self.filament_edits.chamber_temp_c,
                                    0.0..=90.0,
                                    0,
                                    "°C"
                                )
                            );
                            changed |= row!(
                                search,
                                "Bed heat-soak dwell",
                                num(
                                    ui,
                                    "Bed heat-soak dwell",
                                    &mut self.filament_edits.heat_soak_min,
                                    0.0..=60.0,
                                    1,
                                    "min"
                                )
                            );
                            changed |= row!(
                                search,
                                "Aux fan speed",
                                num(
                                    ui,
                                    "Aux fan speed",
                                    &mut self.filament_edits.aux_fan_pct,
                                    0.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            changed |= row!(
                                search,
                                "Exhaust fan speed",
                                num(
                                    ui,
                                    "Exhaust fan speed",
                                    &mut self.filament_edits.exhaust_fan_pct,
                                    0.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            changed |= row!(
                                search,
                                "Post-print fume exhaust",
                                num(
                                    ui,
                                    "Post-print fume exhaust",
                                    &mut self.filament_edits.end_exhaust_fan_pct,
                                    0.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            changed |= row!(
                                search,
                                "Retraction multiplier",
                                num(
                                    ui,
                                    "Retraction multiplier",
                                    &mut self.filament_edits.retract_multiplier,
                                    0.2..=3.0,
                                    2,
                                    ""
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Avoid crossing perimeters",
                                    check(
                                        ui,
                                        "Avoid crossing perimeters",
                                        &mut self.filament_edits.avoid_crossing_perimeters
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer Z offset",
                                    num(
                                        ui,
                                        "First layer Z offset",
                                        &mut self.filament_edits.first_layer_z_offset_mm,
                                        -0.2..=0.2,
                                        3,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Override retraction distance",
                                    check(
                                        ui,
                                        "Override retraction distance",
                                        &mut self.filament_edits.use_retract_override
                                    )
                                );
                                if self.filament_edits.use_retract_override {
                                    changed |= row!(
                                        search,
                                        "Retraction override",
                                        num(
                                            ui,
                                            "Retraction override",
                                            &mut self.filament_edits.retract_override_mm,
                                            0.0..=5.0,
                                            2,
                                            " mm"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Emit Marlin Linear Advance",
                                    check(
                                        ui,
                                        "Emit Marlin Linear Advance (M900)",
                                        &mut self.filament_edits.use_linear_advance
                                    )
                                );
                                if self.filament_edits.use_linear_advance {
                                    changed |= row!(
                                        search,
                                        "Linear Advance K",
                                        num(
                                            ui,
                                            "Linear Advance K",
                                            &mut self.filament_edits.linear_advance_k,
                                            0.0..=2.0,
                                            3,
                                            ""
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Support Z contact gap",
                                    num(
                                        ui,
                                        "Support Z contact gap",
                                        &mut self.filament_edits.support_z_gap_mm,
                                        0.05..=0.60,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Support interface layers",
                                    count(
                                        ui,
                                        "Support interface layers",
                                        &mut self.filament_edits.support_interface_layers,
                                        0..=6
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Support interface spacing",
                                    num(
                                        ui,
                                        "Support interface spacing",
                                        &mut self.filament_edits.support_interface_spacing_mm,
                                        0.2..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_material {
                            self.filament_edits.retract_multiplier = base.retract_multiplier;
                            self.filament_edits.avoid_crossing_perimeters =
                                base.avoid_crossing_perimeters;
                            self.filament_edits.auto_brim_mm = base.auto_brim_mm;
                            self.filament_edits.flow_ratio = base.flow_ratio;
                            self.filament_edits.first_layer_flow_ratio =
                                base.first_layer_flow_ratio;
                            self.filament_edits.shrinkage_xy_pct = base.shrinkage_xy_pct;
                            self.filament_edits.chamber_temp_c = base.chamber_temp_c;
                            self.filament_edits.heat_soak_min = base.heat_soak_min;
                            self.filament_edits.aux_fan_pct = base.aux_fan_pct;
                            self.filament_edits.exhaust_fan_pct = base.exhaust_fan_pct;
                            self.filament_edits.end_exhaust_fan_pct = base.end_exhaust_fan_pct;
                            self.filament_edits.first_layer_z_offset_mm =
                                base.first_layer_z_offset_mm;
                            self.filament_edits.use_retract_override = base.use_retract_override;
                            self.filament_edits.retract_override_mm = base.retract_override_mm;
                            self.filament_edits.use_linear_advance = base.use_linear_advance;
                            self.filament_edits.linear_advance_k = base.linear_advance_k;
                            self.filament_edits.support_z_gap_mm = base.support_z_gap_mm;
                            self.filament_edits.support_interface_layers =
                                base.support_interface_layers;
                            self.filament_edits.support_interface_spacing_mm =
                                base.support_interface_spacing_mm;
                        }
                        changed = true;
                    }
                    ui.add_space(6.0);
                    self.draw_effective_tuning_inspector(ui, palette);
                });
            if changed {
                self.filament_edits.dirty = true;
            }
        });
    }

    pub(super) fn draw_effective_tuning_inspector(&self, ui: &mut egui::Ui, palette: UiPalette) {
        let Some(catalog) = &self.catalog else {
            return;
        };
        let Some(machine) = catalog.machine(&self.machine_id) else {
            return;
        };
        let Some(raw_mat) = catalog.material(&self.material_id) else {
            return;
        };
        let spool_cal = self
            .inventory
            .selected()
            .filter(|s| s.material.eq_ignore_ascii_case(&self.material_id))
            .map(|s| {
                let cal = s.resolved_calibration(&self.machine_id);
                slicebear_core::tuning::SpoolTuningOverride {
                    spool_name: s.name.clone(),
                    nozzle_temp_c: cal.nozzle_temp_c,
                    bed_temp_c: cal.bed_temp_c,
                    flow_ratio: cal.flow_ratio,
                    max_volumetric_flow_mm3_s: cal.max_volumetric_flow_mm3_s,
                    pressure_advance: cal.pressure_advance,
                    retract_mm: cal.retract_mm,
                    wipe_mm: cal.wipe_mm,
                }
            });
        let rows = slicebear_core::tuning::effective_tuning_report(
            &machine.profile,
            self.preset.label(),
            raw_mat,
            &self.material_id,
            spool_cal.as_ref(),
        );
        egui::CollapsingHeader::new("Effective Tuning Inspector (Why these values?)")
            .default_open(false)
            .show(ui, |ui| {
                if self.print_edits.dirty || self.filament_edits.dirty {
                    ui.label(
                        RichText::new(
                            "Showing saved profile values — save edits above to refresh.",
                        )
                        .small()
                        .color(palette.warn_text),
                    );
                    ui.add_space(4.0);
                }
                egui::Grid::new("effective-tuning-grid")
                    .striped(true)
                    .num_columns(3)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Parameter").small().strong());
                        ui.label(RichText::new("Effective value").small().strong());
                        ui.label(RichText::new("Source").small().strong());
                        ui.end_row();
                        for row in rows {
                            let src_color = match row.source {
                                slicebear_core::tuning::TuningSource::ActiveSpool(_) => {
                                    Color32::from_rgb(120, 215, 255)
                                }
                                slicebear_core::tuning::TuningSource::MaterialMachineOverride(
                                    ..,
                                ) => Color32::from_rgb(120, 215, 140),
                                slicebear_core::tuning::TuningSource::HardwareTraits => {
                                    Color32::from_rgb(190, 165, 255)
                                }
                                _ => palette.muted_text,
                            };
                            ui.label(RichText::new(row.label).small());
                            ui.label(RichText::new(row.value).small().strong());
                            ui.label(RichText::new(row.source.label()).small().color(src_color));
                            ui.end_row();
                        }
                    });
            });
    }

    pub(super) fn printers_page(&mut self, ctx: &egui::Context) {
        let base_printer = self
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.machine(&self.machine_id))
            .map(|machine| PrinterEdits::from_profile(&machine.profile));

        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = UiPalette::from_visuals(ui.visuals());
            ui.horizontal(|ui| {
                ui.heading("Printers");
                ui.label(
                    RichText::new(format!(
                        "{} ({} / {})",
                        self.machine_id, self.printer_edits.kinematics, self.printer_edits.firmware
                    ))
                    .color(palette.muted_text),
                );
                if self.printer_edits.dirty {
                    ui.label(RichText::new("* unsaved changes").color(palette.warn_text));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Revert").clicked() {
                        self.sync_edits_from_catalog();
                        self.set_notice(Notice::Info("Reverted printer profile".to_string()));
                    }
                    if ui
                        .button("Setup & tune...")
                        .on_hover_text(
                            "Walk through the machine, filament, test prints, and measured results.",
                        )
                        .clicked()
                    {
                        self.open_setup();
                    }
                    if ui
                        .button("New printer...")
                        .on_hover_text("Create a new printer profile from a starter template.")
                        .clicked()
                    {
                        self.wizard_open = true;
                    }
                    if ui.button("Import from another slicer...").clicked() {
                        self.import_panel.open = !self.import_panel.open;
                    }
                    if ui.button("Save as new...").clicked() {
                        self.printer_edits.save_as_open = !self.printer_edits.save_as_open;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Save printer")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(palette.primary_fill),
                        )
                        .clicked()
                    {
                        match save_printer_edits(
                            &self.config_dir,
                            &self.machine_id,
                            &self.machine_id,
                            &self.printer_edits,
                        ) {
                            Ok(()) => {
                                self.reload_catalog();
                                self.sync_edits_from_catalog();
                                self.mark_settings_stale();
                                self.set_notice(Notice::Info(format!(
                                    "Saved {}.toml",
                                    self.machine_id
                                )));
                            }
                            Err(error) => self.set_notice(Notice::Error(error)),
                        }
                    }
                });
            });
            ui.label(
                RichText::new(format!(
                    "Saves to {}.toml. The firmware it drives is not changed. Hover any setting or (?) for pros & cons.",
                    self.machine_id
                ))
                .small()
                .color(palette.muted_text),
            );
            if let Some(label) = self.profile_example {
                ui.label(RichText::new(label).small().color(palette.muted_text));
            }
            if self.printer_edits.save_as_open {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("New printer name:");
                    ui.text_edit_singleline(&mut self.printer_edits.save_as_name);
                    if ui.button("Create profile").clicked() {
                        let new_id = sanitize_profile_id(&self.printer_edits.save_as_name);
                        if new_id.is_empty() {
                            self.set_notice(Notice::Error(
                                "Enter a valid name for the new printer profile".to_string(),
                            ));
                        } else {
                            let mut copy = self.printer_edits.clone();
                            copy.name = self.printer_edits.save_as_name.trim().to_string();
                            match save_printer_edits(
                                &self.config_dir,
                                &self.machine_id,
                                &new_id,
                                &copy,
                            ) {
                                Ok(()) => {
                                    self.machine_id = new_id.clone();
                                    self.reload_catalog();
                                    self.sync_edits_from_catalog();
                                    self.printer_edits.save_as_open = false;
                                    self.set_notice(Notice::Info(format!(
                                        "Created new printer profile {new_id}.toml"
                                    )));
                                }
                                Err(error) => self.set_notice(Notice::Error(error)),
                            }
                        }
                    }
                });
            }
            if self.import_panel.open {
                ui.add_space(6.0);
                let config_dir = self.config_dir.clone();
                let written = egui::Frame::group(ui.style())
                    .show(ui, |ui| {
                        ui.label(RichText::new("Import from another slicer").strong());
                        self.import_panel.ui(ui, &config_dir)
                    })
                    .inner;
                if written {
                    self.reload_catalog();
                    self.mark_settings_stale();
                    let summary = self
                        .import_panel
                        .take_summary()
                        .unwrap_or_else(|| "Imported profiles".to_string());
                    self.set_notice(Notice::Info(summary));
                }
            }
            ui.separator();
            let mut search = SettingsSearch::load(ui.ctx(), "printers");
            search.ui(ui, "printers");
            ui.add_space(6.0);

            let mut changed = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Extruder & Nozzle",
                        &[
                            "Display name",
                            "Nozzle diameter",
                            "Filament diameter",
                            "Extrusion width",
                            "First layer extrusion width",
                            "First layer height",
                            "Min adaptive layer height",
                            "Max adaptive layer height",
                            "Hotend max flow",
                            "Base retraction",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            if search.hit("Display name") {
                                ui.horizontal(|ui| {
                                    ui.label("Display name");
                                    changed |= ui
                                        .text_edit_singleline(&mut self.printer_edits.name)
                                        .changed();
                                });
                            }
                            changed |= row!(
                                search,
                                "Nozzle diameter",
                                num(
                                    ui,
                                    "Nozzle diameter",
                                    &mut self.printer_edits.nozzle_diameter_mm,
                                    0.2..=1.2,
                                    2,
                                    " mm"
                                )
                            );
                            changed |= row!(
                                search,
                                "Filament diameter",
                                num(
                                    ui,
                                    "Filament diameter",
                                    &mut self.printer_edits.filament_diameter_mm,
                                    1.0..=4.0,
                                    2,
                                    " mm"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Extrusion width",
                                    num(
                                        ui,
                                        "Extrusion width",
                                        &mut self.printer_edits.extrusion_width_mm,
                                        0.2..=1.5,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer extrusion width",
                                    num(
                                        ui,
                                        "First layer extrusion width",
                                        &mut self.printer_edits.first_layer_extrusion_width_mm,
                                        0.2..=1.5,
                                        3,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "First layer height",
                                    num(
                                        ui,
                                        "First layer height",
                                        &mut self.printer_edits.first_layer_height_mm,
                                        0.10..=0.40,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min adaptive layer height",
                                    num(
                                        ui,
                                        "Min adaptive layer height",
                                        &mut self.printer_edits.min_layer_height_mm,
                                        0.04..=0.20,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max adaptive layer height",
                                    num(
                                        ui,
                                        "Max adaptive layer height",
                                        &mut self.printer_edits.max_layer_height_mm,
                                        0.16..=0.60,
                                        2,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Hotend max flow",
                                    num(
                                        ui,
                                        "Hotend max flow",
                                        &mut self.printer_edits.max_volumetric_flow_mm3_s,
                                        4.0..=50.0,
                                        1,
                                        " mm³/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Base retraction",
                                    num(
                                        ui,
                                        "Base retraction",
                                        &mut self.printer_edits.base_retract_mm,
                                        0.0..=8.0,
                                        2,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.name = base.name.clone();
                            self.printer_edits.nozzle_diameter_mm = base.nozzle_diameter_mm;
                            self.printer_edits.filament_diameter_mm = base.filament_diameter_mm;
                            self.printer_edits.extrusion_width_mm = base.extrusion_width_mm;
                            self.printer_edits.first_layer_extrusion_width_mm =
                                base.first_layer_extrusion_width_mm;
                            self.printer_edits.first_layer_height_mm = base.first_layer_height_mm;
                            self.printer_edits.min_layer_height_mm = base.min_layer_height_mm;
                            self.printer_edits.max_layer_height_mm = base.max_layer_height_mm;
                            self.printer_edits.max_volumetric_flow_mm3_s =
                                base.max_volumetric_flow_mm3_s;
                            self.printer_edits.base_retract_mm = base.base_retract_mm;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Build Volume",
                        &["Bed width", "Bed depth", "Bed radius", "Build height"],
                        &search,
                        &mut reset,
                        |ui, _advanced| {
                            if self.printer_edits.bed_shape == "delta_cone" {
                                changed |= row!(
                                    search,
                                    "Bed radius",
                                    num(
                                        ui,
                                        "Bed radius",
                                        &mut self.printer_edits.bed_radius_mm,
                                        50.0..=500.0,
                                        1,
                                        " mm"
                                    )
                                );
                            } else {
                                changed |= row!(
                                    search,
                                    "Bed width",
                                    num(
                                        ui,
                                        "Bed width",
                                        &mut self.printer_edits.bed_x_mm,
                                        50.0..=1000.0,
                                        1,
                                        " mm"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Bed depth",
                                    num(
                                        ui,
                                        "Bed depth",
                                        &mut self.printer_edits.bed_y_mm,
                                        50.0..=1000.0,
                                        1,
                                        " mm"
                                    )
                                );
                            }
                            changed |= row!(
                                search,
                                "Build height",
                                num(
                                    ui,
                                    "Build height",
                                    &mut self.printer_edits.max_z_mm,
                                    20.0..=1000.0,
                                    1,
                                    " mm"
                                )
                            );
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.bed_shape = base.bed_shape.clone();
                            self.printer_edits.bed_x_mm = base.bed_x_mm;
                            self.printer_edits.bed_y_mm = base.bed_y_mm;
                            self.printer_edits.bed_radius_mm = base.bed_radius_mm;
                            self.printer_edits.max_z_mm = base.max_z_mm;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Custom G-code",
                        &[
                            "Start G-code",
                            "End G-code",
                            "Pause G-code",
                            "Filament change G-code",
                        ],
                        &search,
                        &mut reset,
                        |ui, _advanced| {
                            ui.label(
                                RichText::new(
                                    "Placeholders: {bed_temp}, {nozzle_temp}, {machine}, {material}, {safe_z}. Leave Pause or Filament change empty to use the firmware default.",
                                )
                                .small()
                                .color(palette.muted_text),
                            );
                            changed |= gcode_editor(
                                ui,
                                &search,
                                "Start G-code",
                                &mut self.printer_edits.start_gcode,
                            );
                            changed |= gcode_editor(
                                ui,
                                &search,
                                "End G-code",
                                &mut self.printer_edits.end_gcode,
                            );
                            changed |= gcode_editor(
                                ui,
                                &search,
                                "Pause G-code",
                                &mut self.printer_edits.pause_gcode,
                            );
                            changed |= gcode_editor(
                                ui,
                                &search,
                                "Filament change G-code",
                                &mut self.printer_edits.filament_change_gcode,
                            );
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.start_gcode = base.start_gcode.clone();
                            self.printer_edits.end_gcode = base.end_gcode.clone();
                            self.printer_edits.pause_gcode = base.pause_gcode.clone();
                            self.printer_edits.filament_change_gcode =
                                base.filament_change_gcode.clone();
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Motion, Arc Fitting & Z-Hop",
                        &[
                            "Max print speed",
                            "Travel speed",
                            "Max XY velocity",
                            "Max Z velocity",
                            "Max acceleration",
                            "Gantry clearance",
                            "Adaptive Pressure Advance",
                            "Per-feature acceleration",
                            "Enable G2/G3 arc fitting",
                            "Z-hop type",
                            "Z-hop height",
                            "Spiral hop radius",
                            "Quantize Z to leadscrew step",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            changed |= row!(
                                search,
                                "Max print speed",
                                num(
                                    ui,
                                    "Max print speed",
                                    &mut self.printer_edits.max_print_speed_mm_s,
                                    20.0..=400.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            changed |= row!(
                                search,
                                "Travel speed",
                                num(
                                    ui,
                                    "Travel speed",
                                    &mut self.printer_edits.travel_speed_mm_s,
                                    40.0..=500.0,
                                    0,
                                    " mm/s"
                                )
                            );
                            if advanced {
                                changed |= row!(
                                    search,
                                    "Max XY velocity",
                                    num(
                                        ui,
                                        "Max XY velocity",
                                        &mut self.printer_edits.max_speed_xy_mm_s,
                                        40.0..=600.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max Z velocity",
                                    num(
                                        ui,
                                        "Max Z velocity",
                                        &mut self.printer_edits.max_speed_z_mm_s,
                                        2.0..=300.0,
                                        0,
                                        " mm/s"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Max acceleration",
                                    num(
                                        ui,
                                        "Max acceleration",
                                        &mut self.printer_edits.max_accel_mm_s2,
                                        200.0..=15000.0,
                                        0,
                                        " mm/s²"
                                    )
                                );
                                if search.hit("Gantry clearance") {
                                    changed |= ui
                                        .horizontal(|ui| {
                                            let mut resp = ui.add(
                                                egui::Slider::new(
                                                    &mut self.printer_edits.gantry_clearance_mm,
                                                    0.0..=200.0,
                                                )
                                                .fixed_decimals(1)
                                                .suffix(" mm")
                                                .text("Gantry clearance (0 = not set)"),
                                            );
                                            if let Some(help) =
                                                setting_help("Gantry clearance (0 = not set)")
                                            {
                                                resp = resp.on_hover_ui(|ui| {
                                                    render_help_tooltip(
                                                        ui,
                                                        "Gantry clearance (0 = not set)",
                                                        &help,
                                                    )
                                                });
                                                help_badge(
                                                    ui,
                                                    "Gantry clearance (0 = not set)",
                                                    "Gantry clearance (0 = not set)",
                                                );
                                            }
                                            resp.changed()
                                        })
                                        .inner;
                                }
                                changed |= row!(
                                    search,
                                    "Adaptive Pressure Advance",
                                    check(
                                        ui,
                                        "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)",
                                        &mut self.printer_edits.use_adaptive_pa
                                    )
                                );
                                if self.printer_edits.use_adaptive_pa {
                                    for (label, value) in [
                                        ("Outer wall PA", &mut self.printer_edits.pa_outer_wall),
                                        ("Inner wall PA", &mut self.printer_edits.pa_inner_wall),
                                        ("Infill PA", &mut self.printer_edits.pa_infill),
                                        ("Overhang PA", &mut self.printer_edits.pa_overhang),
                                        (
                                            "First layer PA",
                                            &mut self.printer_edits.pa_first_layer,
                                        ),
                                    ] {
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 0.0..=0.20, 3, "")
                                        );
                                    }
                                    changed |= row!(
                                        search,
                                        "PA smooth time",
                                        num(
                                            ui,
                                            "PA smooth time (Klipper)",
                                            &mut self.printer_edits.pa_smooth_time_s,
                                            0.010..=0.100,
                                            3,
                                            " s"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Per-feature acceleration",
                                    check(
                                        ui,
                                        "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)",
                                        &mut self.printer_edits.use_per_feature_accel
                                    )
                                );
                                if self.printer_edits.use_per_feature_accel {
                                    let cap = self.printer_edits.max_accel_mm_s2.max(50.0);
                                    for (label, value) in [
                                        (
                                            "Outer wall accel",
                                            &mut self.printer_edits.accel_outer_wall_mm_s2,
                                        ),
                                        (
                                            "Inner wall accel",
                                            &mut self.printer_edits.accel_inner_wall_mm_s2,
                                        ),
                                        (
                                            "Infill accel",
                                            &mut self.printer_edits.accel_infill_mm_s2,
                                        ),
                                        (
                                            "First layer accel",
                                            &mut self.printer_edits.accel_first_layer_mm_s2,
                                        ),
                                        (
                                            "Overhang accel",
                                            &mut self.printer_edits.accel_overhang_mm_s2,
                                        ),
                                    ] {
                                        changed |= row!(
                                            search,
                                            label,
                                            num(ui, label, value, 50.0..=cap, 0, " mm/s²")
                                        );
                                    }
                                }
                                changed |= row!(
                                    search,
                                    "Enable G2/G3 arc fitting",
                                    check(
                                        ui,
                                        "Enable G2/G3 arc fitting",
                                        &mut self.printer_edits.arc_fitting_enabled
                                    )
                                );
                                if self.printer_edits.arc_fitting_enabled {
                                    changed |= row!(
                                        search,
                                        "Arc chordal tolerance",
                                        num(
                                            ui,
                                            "Arc chordal tolerance",
                                            &mut self.printer_edits.arc_chordal_tolerance_mm,
                                            0.002..=0.05,
                                            4,
                                            " mm"
                                        )
                                    );
                                }
                                if search.hit("Z-hop type") {
                                    ui.horizontal(|ui| {
                                        ui.label("Z-hop type");
                                        changed |= choice(
                                            ui,
                                            "pr-zhop-type",
                                            &mut self.printer_edits.zhop_type,
                                            &[
                                                ("normal", "normal"),
                                                ("slope", "slope"),
                                                ("spiral", "spiral"),
                                            ],
                                        );
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Z-hop height",
                                    num(
                                        ui,
                                        "Z-hop height",
                                        &mut self.printer_edits.zhop_height_mm,
                                        0.0..=2.0,
                                        2,
                                        " mm"
                                    )
                                );
                                if self.printer_edits.zhop_type == "spiral" {
                                    changed |= row!(
                                        search,
                                        "Spiral hop radius",
                                        num(
                                            ui,
                                            "Spiral hop radius",
                                            &mut self.printer_edits.zhop_spiral_radius_mm,
                                            0.1..=5.0,
                                            2,
                                            " mm"
                                        )
                                    );
                                }
                                changed |= row!(
                                    search,
                                    "Quantize Z to leadscrew step",
                                    check(
                                        ui,
                                        "Quantize Z to leadscrew step",
                                        &mut self.printer_edits.quantize_to_leadscrew
                                    )
                                );
                                if self.printer_edits.quantize_to_leadscrew {
                                    changed |= row!(
                                        search,
                                        "Leadscrew step",
                                        num(
                                            ui,
                                            "Leadscrew step",
                                            &mut self.printer_edits.leadscrew_step_mm,
                                            0.005..=0.5,
                                            3,
                                            " mm"
                                        )
                                    );
                                }
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.max_print_speed_mm_s = base.max_print_speed_mm_s;
                            self.printer_edits.travel_speed_mm_s = base.travel_speed_mm_s;
                            self.printer_edits.max_speed_xy_mm_s = base.max_speed_xy_mm_s;
                            self.printer_edits.max_speed_z_mm_s = base.max_speed_z_mm_s;
                            self.printer_edits.max_accel_mm_s2 = base.max_accel_mm_s2;
                            self.printer_edits.gantry_clearance_mm = base.gantry_clearance_mm;
                            self.printer_edits.use_adaptive_pa = base.use_adaptive_pa;
                            self.printer_edits.pa_outer_wall = base.pa_outer_wall;
                            self.printer_edits.pa_inner_wall = base.pa_inner_wall;
                            self.printer_edits.pa_infill = base.pa_infill;
                            self.printer_edits.pa_overhang = base.pa_overhang;
                            self.printer_edits.pa_first_layer = base.pa_first_layer;
                            self.printer_edits.pa_smooth_time_s = base.pa_smooth_time_s;
                            self.printer_edits.use_per_feature_accel = base.use_per_feature_accel;
                            self.printer_edits.accel_outer_wall_mm_s2 = base.accel_outer_wall_mm_s2;
                            self.printer_edits.accel_inner_wall_mm_s2 = base.accel_inner_wall_mm_s2;
                            self.printer_edits.accel_infill_mm_s2 = base.accel_infill_mm_s2;
                            self.printer_edits.accel_first_layer_mm_s2 =
                                base.accel_first_layer_mm_s2;
                            self.printer_edits.accel_overhang_mm_s2 = base.accel_overhang_mm_s2;
                            self.printer_edits.arc_fitting_enabled = base.arc_fitting_enabled;
                            self.printer_edits.arc_chordal_tolerance_mm =
                                base.arc_chordal_tolerance_mm;
                            self.printer_edits.zhop_type = base.zhop_type.clone();
                            self.printer_edits.zhop_height_mm = base.zhop_height_mm;
                            self.printer_edits.zhop_spiral_radius_mm = base.zhop_spiral_radius_mm;
                            self.printer_edits.quantize_to_leadscrew = base.quantize_to_leadscrew;
                            self.printer_edits.leadscrew_step_mm = base.leadscrew_step_mm;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Part Cooling & CPAP",
                        &[
                            "Max power cap",
                            "Min spin floor",
                            "Blower type",
                            "Overhang boost",
                            "Fan lead time",
                            "Min layer time",
                            "Min slowdown speed",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            let cap_changed = row!(
                                search,
                                "Max power cap",
                                num(
                                    ui,
                                    "Max power cap",
                                    &mut self.printer_edits.max_power_cap_pct,
                                    1.0..=100.0,
                                    0,
                                    "%"
                                )
                            );
                            if cap_changed {
                                if self.printer_edits.min_spin_floor_pct
                                    >= self.printer_edits.max_power_cap_pct
                                {
                                    self.printer_edits.min_spin_floor_pct =
                                        (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                                }
                                changed = true;
                            }
                            let max_floor = (self.printer_edits.max_power_cap_pct - 1.0).max(0.0);
                            changed |= row!(
                                search,
                                "Min spin floor",
                                num(
                                    ui,
                                    "Min spin floor",
                                    &mut self.printer_edits.min_spin_floor_pct,
                                    0.0..=max_floor,
                                    0,
                                    "%"
                                )
                            );
                            if advanced {
                                if search.hit("Blower type") {
                                    ui.horizontal(|ui| {
                                        ui.label("Blower type");
                                        changed |= ui
                                            .text_edit_singleline(
                                                &mut self.printer_edits.cooling_type,
                                            )
                                            .changed();
                                    });
                                }
                                changed |= row!(
                                    search,
                                    "Overhang boost",
                                    num(
                                        ui,
                                        "Overhang boost",
                                        &mut self.printer_edits.overhang_boost_pct,
                                        0.0..=100.0,
                                        0,
                                        "%"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Fan lead time",
                                    num(
                                        ui,
                                        "Fan lead time",
                                        &mut self.printer_edits.fan_lead_time_ms,
                                        0.0..=2000.0,
                                        0,
                                        " ms"
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Min layer time",
                                    num(
                                        ui,
                                        "Min layer time (0 = off)",
                                        &mut self.printer_edits.min_layer_time_s,
                                        0.0..=60.0,
                                        1,
                                        " s"
                                    )
                                );
                                if self.printer_edits.min_layer_time_s > 0.0 {
                                    changed |= row!(
                                        search,
                                        "Min slowdown speed",
                                        num(
                                            ui,
                                            "Min slowdown speed",
                                            &mut self.printer_edits.min_print_speed_mm_s,
                                            1.0..=100.0,
                                            1,
                                            " mm/s"
                                        )
                                    );
                                }
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.cooling_type = base.cooling_type.clone();
                            self.printer_edits.max_power_cap_pct = base.max_power_cap_pct;
                            self.printer_edits.min_spin_floor_pct = base.min_spin_floor_pct;
                            self.printer_edits.overhang_boost_pct = base.overhang_boost_pct;
                            self.printer_edits.fan_lead_time_ms = base.fan_lead_time_ms;
                            self.printer_edits.min_layer_time_s = base.min_layer_time_s;
                            self.printer_edits.min_print_speed_mm_s = base.min_print_speed_mm_s;
                        }
                        changed = true;
                    }

                    let mut reset = false;
                    settings_card(
                        ui,
                        palette,
                        "Bed Probe & Mesh",
                        &[
                            "Probe type",
                            "Adaptive bed mesh",
                            "Emit mesh command in G-code",
                            "Adaptive mesh margin",
                        ],
                        &search,
                        &mut reset,
                        |ui, advanced| {
                            if search.hit("Probe type") {
                                let previous = self.printer_edits.probe_type.clone();
                                ui.horizontal(|ui| {
                                    ui.label("Probe type");
                                    changed |= choice(
                                        ui,
                                        "pr-probe-type",
                                        &mut self.printer_edits.probe_type,
                                        &[
                                            ("none", "none"),
                                            ("bltouch", "bltouch"),
                                            ("eddy", "eddy"),
                                            ("load_cell", "load_cell"),
                                        ],
                                    );
                                });
                                if self.printer_edits.probe_type != previous
                                    && self.printer_edits.probe_type == "none"
                                {
                                    self.printer_edits.mesh_in_gcode = false;
                                }
                            }
                            if advanced && self.printer_edits.probe_type != "none" {
                                changed |= row!(
                                    search,
                                    "Adaptive bed mesh",
                                    check(
                                        ui,
                                        "Adaptive bed mesh",
                                        &mut self.printer_edits.adaptive_mesh
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Emit mesh command in G-code",
                                    check(
                                        ui,
                                        "Emit mesh command in G-code",
                                        &mut self.printer_edits.mesh_in_gcode
                                    )
                                );
                                changed |= row!(
                                    search,
                                    "Adaptive mesh margin",
                                    num(
                                        ui,
                                        "Adaptive mesh margin",
                                        &mut self.printer_edits.adaptive_margin_mm,
                                        0.0..=50.0,
                                        1,
                                        " mm"
                                    )
                                );
                            }
                        },
                    );
                    if reset {
                        if let Some(base) = &base_printer {
                            self.printer_edits.probe_type = base.probe_type.clone();
                            self.printer_edits.adaptive_mesh = base.adaptive_mesh;
                            self.printer_edits.mesh_in_gcode = base.mesh_in_gcode;
                            self.printer_edits.adaptive_margin_mm = base.adaptive_margin_mm;
                        }
                        changed = true;
                    }

                    if self.printer_edits.has_network {
                        let mut reset = false;
                        settings_card(
                            ui,
                            palette,
                            "Network & Dispatch",
                            &[
                                "Host",
                                "Port",
                                "Wake printer on upload",
                                "Power device",
                                "Auto-start print after upload",
                            ],
                            &search,
                            &mut reset,
                            |ui, advanced| {
                                ui.label(
                                    RichText::new(format!(
                                        "Protocol: {}",
                                        self.printer_edits.network_protocol
                                    ))
                                    .small()
                                    .color(palette.muted_text),
                                );
                                if search.hit("Host") {
                                    ui.horizontal(|ui| {
                                        ui.label("Host");
                                        changed |= ui
                                            .text_edit_singleline(
                                                &mut self.printer_edits.network_host,
                                            )
                                            .changed();
                                    });
                                }
                                if search.hit("Port") {
                                    ui.horizontal(|ui| {
                                        ui.label("Port");
                                        changed |= ui
                                            .add(
                                                egui::DragValue::new(
                                                    &mut self.printer_edits.network_port,
                                                )
                                                .range(1..=65535),
                                            )
                                            .changed();
                                    });
                                }
                                if advanced {
                                    changed |= row!(
                                        search,
                                        "Wake printer on upload",
                                        check(
                                            ui,
                                            "Wake printer on upload",
                                            &mut self.printer_edits.wake_on_upload
                                        )
                                    );
                                    if self.printer_edits.wake_on_upload
                                        && search.hit("Power device")
                                    {
                                        ui.horizontal(|ui| {
                                            ui.label("Power device");
                                            changed |= ui
                                                .text_edit_singleline(
                                                    &mut self.printer_edits.power_device,
                                                )
                                                .changed();
                                        });
                                    }
                                    changed |= row!(
                                        search,
                                        "Auto-start print after upload",
                                        check(
                                            ui,
                                            "Auto-start print after upload",
                                            &mut self.printer_edits.auto_start_print
                                        )
                                    );
                                }
                            },
                        );
                        if reset {
                            if let Some(base) = &base_printer {
                                self.printer_edits.network_host = base.network_host.clone();
                                self.printer_edits.network_port = base.network_port;
                                self.printer_edits.wake_on_upload = base.wake_on_upload;
                                self.printer_edits.power_device = base.power_device.clone();
                                self.printer_edits.auto_start_print = base.auto_start_print;
                            }
                            changed = true;
                        }
                    }

                    // These two cards own their own state and are not part of the row search.
                    if !search.active() {
                        let mut fw_updated = false;
                        if let Some(machine) = self
                            .catalog
                            .as_ref()
                            .and_then(|c| c.machine(&self.machine_id))
                        {
                            let toml_path =
                                self.config_dir.join(format!("{}.toml", self.machine_id));
                            let profile = machine.profile.clone();
                            let active_material = self
                                .catalog
                                .as_ref()
                                .and_then(|c| c.material(&self.material_id))
                                .map(|m| m.resolved(&self.machine_id));
                            section_card(ui, palette, "Firmware Sync & Drift Guard", |ui| {
                                fw_updated = self.firmware_sync.show(
                                    ui,
                                    &profile,
                                    active_material.as_ref(),
                                    &toml_path,
                                );
                            });
                            section_card(ui, palette, "Mod & Hardware Physics Wizard", |ui| {
                                fw_updated |= self.mod_wizard.show(ui, &profile, &toml_path);
                            });
                        }
                        if fw_updated {
                            self.reload_catalog();
                            self.sync_edits_from_catalog();
                            self.mark_settings_stale();
                            self.set_notice(Notice::Info(format!(
                                "Synced firmware values into {}.toml",
                                self.machine_id
                            )));
                        }
                    }
                });
            if changed {
                self.printer_edits.dirty = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::setting_help;

    #[test]
    fn every_setting_has_pros_and_cons_help() {
        const KEYS: &[&str] = &[
            // num
            "Adaptive mesh margin",
            "Arc chordal tolerance",
            "Auto model brim",
            "Auto-arrange part gap",
            "Base retraction",
            "Bed depth",
            "Bed radius",
            "Bed width",
            "Branch spacing",
            "Build height",
            "Elephant-foot compensation",
            "XY hole compensation",
            "XY contour compensation",
            "External perimeters",
            "Extrusion width",
            "Fan lead time",
            "Filament diameter",
            "Fill density",
            "First layer",
            "First layer Z offset",
            "First layer extrusion width",
            "First layer flow ratio",
            "First layer height",
            "First layer PA",
            "First layer accel",
            "Flow ratio",
            "Gantry clearance (0 = not set)",
            "Hotend max flow",
            "Infill / perimeter overlap",
            "Infill PA",
            "Infill accel",
            "Inner wall PA",
            "Inner wall accel",
            "Layer height",
            "Leadscrew step",
            "Linear Advance K",
            "Max XY velocity",
            "Max Z velocity",
            "Max acceleration",
            "Max adaptive layer height",
            "Max branch lean drift",
            "Max power cap",
            "Max print speed",
            "Max volumetric flow",
            "Min adaptive layer height",
            "Min layer time (0 = off)",
            "Min overhang area (0 = all)",
            "Min slowdown speed",
            "Min spin floor",
            "Minimum travel for retract",
            "Nozzle diameter",
            "Outer wall PA",
            "Outer wall accel",
            "Overhang 10-25% speed",
            "Overhang 25-50% speed",
            "Overhang 50-75% speed",
            "Overhang 75%+ speed",
            "Overhang PA",
            "Overhang accel",
            "Overhang angle threshold",
            "Overhang boost",
            "PA smooth time (Klipper)",
            "Perimeters",
            "Retract speed",
            "Retraction multiplier",
            "Retraction override",
            "Scarf length",
            "Skirt distance",
            "Small perimeter radius (0 = off)",
            "Small perimeter speed",
            "Solid infill",
            "Sparse infill",
            "Spiral hop radius",
            "Support Z contact gap",
            "Support interface spacing",
            "Travel speed",
            "Trunk diameter",
            "XY model clearance",
            "Z-hop height",
            // count
            "Bed temperature (°C)",
            "Bottom solid layers",
            "Bridge fan speed",
            "Disable fan for first N layers",
            "First layer bed (°C)",
            "First layer nozzle (°C)",
            "Full fan speed at layer",
            "Max fan speed",
            "Min fan speed",
            "Nozzle temperature (°C)",
            "Perimeters (walls)",
            "Scarf steps",
            "Skirt loops",
            "Support interface layers",
            "Top solid layers",
            // check
            "Adaptive Pressure Advance (SET_PRESSURE_ADVANCE / M900)",
            "Adaptive bed mesh",
            "Adaptive layer height",
            "Auto-start print after upload",
            "Avoid crossing perimeters",
            "Build plate only",
            "CPAP overhang fan boost",
            "Emit Marlin Linear Advance (M900)",
            "Emit mesh command in G-code",
            "Enable G2/G3 arc fitting",
            "Extra perimeters on overhangs",
            "Generate organic tree supports",
            "Graduated overhang slowdown",
            "Iron top surfaces (low flow)",
            "Only retract when crossing perimeters",
            "Override retraction distance",
            "Per-feature acceleration (SET_VELOCITY_LIMIT / M204)",
            "Print one object at a time",
            "Quantize Z to leadscrew step",
            "Reverse odd-layer overhang walls",
            "Scarf seams (experimental)",
            "Wake printer on upload",
            // custom G-code editors
            "Start G-code",
            "End G-code",
            "Pause G-code",
            "Filament change G-code",
            // choice & combos
            "fl-polymer",
            "pr-probe-type",
            "pr-zhop-type",
            "ps-perimeter-engine",
            "ps-seam-pos",
            "ps-wall-ordering",
            "ps-infill-pattern",
            // quick settings
            "Preset",
            "Smart Auto-Prepare",
            "Tree supports",
            "Brim",
            "Brim width",
            "Infill",
        ];
        for key in KEYS {
            let help = setting_help(key)
                .unwrap_or_else(|| panic!("missing pros/cons help for setting key {key:?}"));
            assert!(!help.summary.trim().is_empty(), "empty summary for {key:?}");
            assert!(!help.pros.trim().is_empty(), "empty pros for {key:?}");
            assert!(!help.cons.trim().is_empty(), "empty cons for {key:?}");
        }
    }
}
