# Tray icons

`demo-32.png` and `demo-64.png` are the neutral "eq" tile of the demo build
(and of any build without its own tray icon): the `raised` fill (#151515) with
an ivory (#e6dfd1) "eq" in Inter SemiBold, corners rounded to 22 % like the tile
in the window. They are generated with ImageMagick 7, from `crates/equil-ui`:

```sh
for s in 32 64; do
  magick -size ${s}x${s} xc:none -fill '#151515' \
    -draw "roundrectangle 0,0 $((s-1)),$((s-1)) $((s*22/100)),$((s*22/100))" \
    -font assets/fonts/Inter-SemiBold.ttf -fill '#e6dfd1' -pointsize $((s/2)) \
    -gravity center -annotate +0+0 'eq' PNG32:assets/tray/demo-$s.png
done
```

A project replaces them with `branding.tray_icon_png`.
