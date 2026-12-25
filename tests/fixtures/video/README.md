# Small videos

Two frames of ffmpeg's test pattern at 64 × 48 pixels, as MP4 (H.264),
QuickTime (H.264) and WebM (VP9). Made with ffmpeg 9:

```sh
ffmpeg -f lavfi -i testsrc=s=64x48:d=0.4:r=5 -c:v libx264 -preset veryslow -crf 40 \
  -pix_fmt yuv420p -map_metadata -1 -fflags +bitexact -movflags +faststart \
  -bsf:v filter_units=remove_types=6 tiny.mp4
ffmpeg -i tiny.mp4 -c copy -map_metadata -1 -fflags +bitexact tiny.mov
ffmpeg -f lavfi -i testsrc=s=64x48:d=0.4:r=5 -c:v libvpx-vp9 -crf 50 -b:v 0 \
  -pix_fmt yuv420p -map_metadata -1 -fflags +bitexact tiny.webm
```
