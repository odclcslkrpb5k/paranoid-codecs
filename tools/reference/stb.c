/* The conformance reference of paranoid-tga, paranoid-bmp, paranoid-psd and paranoid-hdr: stb_image, on a file on standard
 * input: "WIDTH HEIGHT CHANNELS\n", then the samples (floats, of a picture of light). Exit status 0 on success, 2 when it is refused. Test code: it
 * runs in the build container, on BMP Suite's files and those the tests make. */
#include <stdio.h>
#include <stdlib.h>
#define STB_IMAGE_IMPLEMENTATION
#define STBI_ONLY_TGA
#define STBI_ONLY_BMP
#define STBI_ONLY_PSD
#define STBI_ONLY_HDR
#include "/opt/stb/stb_image.h"

int main(void) {
  size_t size = 0, room = 1 << 20;
  unsigned char *data = malloc(room);
  if (!data) return 3;
  for (size_t got; (got = fread(data + size, 1, room - size, stdin)) > 0;) {
    size += got;
    if (size == room && !(data = realloc(data, room *= 2))) return 3;
  }
  int width, height, channels;
  if (stbi_is_hdr_from_memory(data, (int)size)) {
    float *light = stbi_loadf_from_memory(data, (int)size, &width, &height, &channels, 0);
    if (!light) return 2;
    printf("%d %d %d\n", width, height, channels);
    fwrite(light, (size_t)channels * sizeof *light, (size_t)width * (size_t)height, stdout);
    return fflush(stdout) == 0 ? 0 : 3;
  }
  unsigned char *pixels = stbi_load_from_memory(data, (int)size, &width, &height, &channels, 0);
  if (!pixels) return 2;
  printf("%d %d %d\n", width, height, channels);
  fwrite(pixels, (size_t)channels, (size_t)width * (size_t)height, stdout);
  return fflush(stdout) == 0 ? 0 : 3;
}
