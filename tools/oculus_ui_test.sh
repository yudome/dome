#!/usr/bin/env bash
. "${BASH_SOURCE[0]%/*}/lib.sh"

work=$(mktemp -d)
[ "${KEEP_SHOTS:-}" ] || trap 'rm -rf "${work:?}"' EXIT
place=${TEST_SRCDIR:-$ROOT}/apps/oculus
binary=$place/oculus
[ "${TEST_SRCDIR:-}" ] || binary=$BIN/apps/oculus/oculus
export MEDIA=$work/testmedia SHOTS=$work/shots SDL_VIDEODRIVER=${SDL_VIDEODRIVER:-offscreen} SDL_AUDIODRIVER=${SDL_AUDIODRIVER:-dummy}
video=$MEDIA/video
mkdir -p "$SHOTS" "$video" "$MEDIA"/{music,plain,images}

make() {
	ffmpeg -loglevel error -y "$@" </dev/null
}

printf '1\n00:00:01,000 --> 00:00:20,000\nHello from English subs\n' >"$video/en.srt"
printf '1\n00:00:01,000 --> 00:00:20,000\nBonjour sous-titres\n' >"$video/fr.srt"
make -f lavfi -i testsrc2=size=1280x720:rate=30:duration=40 -f lavfi -i sine=frequency=440:duration=40 -i "$video/en.srt" -i "$video/fr.srt" \
	-map 0 -map 1 -map 2 -map 3 -c:v libx264 -pix_fmt yuv420p -g 30 -c:a aac -c:s srt \
	-metadata:s:s:0 language=eng -metadata:s:s:0 title=English -metadata:s:s:1 language=fra "$video/ep1.mkv"
make -f lavfi -i testsrc=size=1920x1080:rate=24:duration=20 -f lavfi -i sine=frequency=330:duration=20 \
	-c:v libx264 -pix_fmt yuv420p -c:a aac "$video/ep2.mp4"
make -f lavfi -i sine=frequency=520:duration=60 -metadata title='Plain Song' -c:a libmp3lame "$MEDIA/plain/song.mp3"
make -f lavfi -i mandelbrot=size=600x600:rate=1 -frames:v 1 "$MEDIA/images/still.png"
make -f lavfi -i sine=frequency=260:duration=90 -i "$MEDIA/images/still.png" -map 0 -map 1 -c:a libmp3lame -c:v mjpeg \
	-disposition:v attached_pic -metadata title='Cover Song' "$MEDIA/music/cover_song.mp3"

failed=()
for script in "$place"/tests/ui/*.txt; do
	echo "ui ${script##*/}"
	"$binary" --drive "$script" || failed+=("${script##*/}")
done
echo "shots in $SHOTS"
[ ${#failed[@]} = 0 ] || die "ui scenarios failed: ${failed[*]}"
