/* The WebP conformance reference (crates/webp/tests/conformance.rs): reads the WebP on standard input
 * with libwebp and writes, for each frame, a line
 *   "frame X Y WIDTH HEIGHT DURATION DISPOSE BLEND\n"
 * then its WIDTH * HEIGHT * 4 bytes, red, green, blue and alpha as WebPDecodeRGBA gives them; and first
 *   "webp WIDTH HEIGHT ALPHA FRAMES LOOPS BACKGROUND\n" (FRAMES 1 for a still picture).
 *
 * Exit status 0 on success, 2 when libwebp reports an error. Test code: it runs in the build container,
 * compiled by the test, on libwebp's own files and those the tests make. */
#include <stdio.h>
#include <stdlib.h>
#include <webp/decode.h>
#include <webp/demux.h>

int main(void) {
  size_t size = 0, room = 1 << 20;
  uint8_t *data = malloc(room);
  if (!data) return 3;
  for (size_t got; (got = fread(data + size, 1, room - size, stdin)) > 0;) {
    size += got;
    if (size == room && !(data = realloc(data, room *= 2))) return 3;
  }
  WebPData whole = {data, size};
  WebPDemuxer *demux = WebPDemux(&whole);
  if (!demux) return 2;
  uint32_t flags = WebPDemuxGetI(demux, WEBP_FF_FORMAT_FLAGS);
  printf("webp %u %u %d %u %u %u\n", WebPDemuxGetI(demux, WEBP_FF_CANVAS_WIDTH),
         WebPDemuxGetI(demux, WEBP_FF_CANVAS_HEIGHT), (flags & ALPHA_FLAG) != 0,
         WebPDemuxGetI(demux, WEBP_FF_FRAME_COUNT), WebPDemuxGetI(demux, WEBP_FF_LOOP_COUNT),
         WebPDemuxGetI(demux, WEBP_FF_BACKGROUND_COLOR));
  WebPIterator frame;
  if (WebPDemuxGetFrame(demux, 1, &frame)) {
    do {
      int width = 0, height = 0;
      uint8_t *pixels = WebPDecodeRGBA(frame.fragment.bytes, frame.fragment.size, &width, &height);
      if (!pixels) return 2;
      printf("frame %d %d %d %d %d %d %d\n", frame.x_offset, frame.y_offset, width, height,
             frame.duration, frame.dispose_method == WEBP_MUX_DISPOSE_BACKGROUND,
             frame.blend_method == WEBP_MUX_BLEND);
      fwrite(pixels, 4, (size_t)width * (size_t)height, stdout);
      WebPFree(pixels);
    } while (WebPDemuxNextFrame(&frame));
  }
  WebPDemuxReleaseIterator(&frame);
  WebPDemuxDelete(demux);
  free(data);
  return fflush(stdout) == 0 ? 0 : 3;
}
