# App icon

`default.png` is the app icon of a project without `branding.logo`: the
neutral "eq" tile of the demo build at 256 px, the same tile as the tray icons
in `crates/equil-ui/assets/tray`. It is generated with ImageMagick 7, from the
repository root:

```sh
s=256
magick -size ${s}x${s} xc:none -fill '#151515' \
  -draw "roundrectangle 0,0 $((s-1)),$((s-1)) $((s*22/100)),$((s*22/100))" \
  -font crates/equil-ui/assets/fonts/Inter-SemiBold.ttf -fill '#e6dfd1' \
  -pointsize $((s/2)) -gravity center -annotate +0+0 'eq' \
  -define png:exclude-chunks=date,time PNG32:crates/equil-format/assets/icon/default.png
```
