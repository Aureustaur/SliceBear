#!/usr/bin/env fish
set -l repo /home/aureus/Nextcloud/Projects/SliceBear
set -l out_dir $repo/docs/screenshots
mkdir -p $out_dir

if not pgrep -x slicebear-ui >/dev/null
    slicebear-ui &
    sleep 2
end

set -l shots \
    "plater-model.png|Plater tab (Model view): load a model on Bearpole, show the 6-axis gizmo, transform handles, and Overhangs heatmap" \
    "plater-sliced.png|Plater tab (Layers view): slice on Bearpole and show 3D GPU toolpaths and tree supports" \
    "print-settings.png|Print Settings tab: show layer, wall, infill, first-layer, and tree support controls" \
    "printers-duct.png|Printers tab: show Bearpole config and 36-sector fan-duct map" \
    "setup-tune.png|Printers -> Setup & Tune: show Printer x Material best-practices starter table" \
    "calibrate.png|Calibrate tab: show Quick Tune / calibration tower generator and profile + spool write-back" \
    "spools.png|Spools tab: show filament stock bars and per-spool calibrated overrides" \
    "about.png|About tab: show current version and opt-in GitHub updater"

for item in $shots
    set -l parts (string split "|" $item)
    set -l file $parts[1]
    set -l desc $parts[2]
    echo ""
    echo "==> Next shot: $file"
    echo "    $desc"
    read -P "    Press Enter, then click the SliceBear window (3s timer)... "
    sleep 3
    spectacle -a -b -n -o "$out_dir/$file"
    if test -f "$out_dir/$file"
        echo "    Saved $out_dir/$file"
    else
        echo "    Failed to save $file"
    end
end

echo ""
echo "Done. Captured files:"
ls -lh $out_dir
