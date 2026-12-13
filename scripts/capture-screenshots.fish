#!/usr/bin/env fish
set -l repo /home/aureus/Nextcloud/Projects/SliceBear
set -l out_dir $repo/docs/screenshots
mkdir -p $out_dir

if not pgrep -x slicebear-ui >/dev/null
    slicebear-ui &
    sleep 2
end

set -l shots     "plater-sliced.png|Plater tab: load tests/Lion Effector OG rods - 75mm.STL, slice on Bearpole, show 3D toolpaths"     "print-settings.png|Print Settings tab: show layer, wall, infill, and support controls"     "printers-duct.png|Printers tab (or Mod Wizard): show Bearpole config and 36-sector fan-duct map"     "calibrate.png|Calibrate tab: show tower generator and profile write-back"     "about.png|About tab: show v1.18.0 and opt-in GitHub updater"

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
