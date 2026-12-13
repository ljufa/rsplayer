#!/bin/sh
# Regenerate the decoder fixtures (SBC, AAC, aptX) with ffmpeg.
set -e
cd "$(dirname "$0")"
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=1" \
  -f lavfi -i "sine=frequency=1000:sample_rate=44100:duration=1" \
  -filter_complex "[0][1]amerge=inputs=2" -ac 2 -c:a sbc -b:a 328k -f sbc sine.sbc
ffmpeg -hide_banner -loglevel error -y -f sbc -i sine.sbc -f s16le -ac 2 sine_ffmpeg.s16
# joint stereo (ffmpeg picks it at lower bitrates)
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=1" \
  -f lavfi -i "sine=frequency=1000:sample_rate=44100:duration=1" \
  -filter_complex "[0][1]amerge=inputs=2" -ac 2 -c:a sbc -b:a 128k -f sbc sine_joint.sbc
ffmpeg -hide_banner -loglevel error -y -f sbc -i sine_joint.sbc -f s16le -ac 2 sine_joint_ffmpeg.s16
# AAC-LC in LOAS/LATM (A2DP carries the inner AudioMuxElement in each RTP packet)
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=1" \
  -f lavfi -i "sine=frequency=1000:sample_rate=44100:duration=1" \
  -filter_complex "[0][1]amerge=inputs=2" -ac 2 -c:a aac -profile:a aac_low -b:a 256k -f latm sine.latm
ffmpeg -hide_banner -loglevel error -y -f loas -i sine.latm -f s16le -ac 2 sine_latm_ffmpeg.s16
# aptX and aptX HD (raw codewords; A2DP sends aptX without RTP, aptX HD with RTP)
for codec in aptx aptx_hd; do
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=1" \
    -f lavfi -i "sine=frequency=1000:sample_rate=44100:duration=1" \
    -filter_complex "[0][1]amerge=inputs=2" -ac 2 -c:a $codec -f $codec sine.$codec
  ffmpeg -hide_banner -loglevel error -y -f $codec -i sine.$codec -f s16le -ac 2 sine_${codec}_ffmpeg.s16
done
