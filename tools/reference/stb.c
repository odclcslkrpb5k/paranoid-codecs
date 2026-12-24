/* The conformance reference of paranoid-tga, paranoid-bmp and paranoid-psd: stb_image, on a file on standard input:
 * "WIDTH HEIGHT CHANNELS\n", then the samples. Exit status 0 on success, 2 when it is refused. Test code: it
 * runs in the build container, on BMP Suite's files and those the tests make. */
#include <stdio.h>
#include <stdlib.h>
#define STB_IMAGE_IMPLEMENTATION
#define STBI_ONLY_TGA
#define STBI_ONLY_BMP
#define STBI_ONLY_PSD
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
  unsigned char *pixels = stbi_load_from_memory(data, (int)size, &width, &height, &channels, 0);
  if (!pixels) return 2;
  printf("%d %d %d\n", width, height, channels);
  fwrite(pixels, (size_t)channels, (size_t)width * (size_t)height, stdout);
  return fflush(stdout) == 0 ? 0 : 3;
}
