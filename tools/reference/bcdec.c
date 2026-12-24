/* The conformance reference of paranoid-dds: bcdec, on squares on standard input, packed as the argument says (1 to
 * 7, and s after it for those with a sign). Out come 16 pixels of each: 4 bytes, but 1 for BC4 and 2 for BC5, and 3
 * halves for BC6H. Test code: it runs in the build container, on squares the tests make. */
#include <stdio.h>
#include <string.h>
#define BCDEC_BC4BC5_PRECISE
#define BCDEC_IMPLEMENTATION
#include "/opt/bcdec/bcdec.h"

int main(int argc, char **argv) {
  if (argc != 2) return 3;
  const int kind = argv[1][0] - '0', is_signed = argv[1][1] == 's';
  const size_t size = kind == 1 || kind == 4 ? 8 : 16;
  unsigned char in[16];
  while (fread(in, 1, size, stdin) == size) {
    unsigned char out[96];
    size_t len = 64;
    memset(out, 0, sizeof out);
    switch (kind) {
      case 1: bcdec_bc1(in, out, 16); break;
      case 2: bcdec_bc2(in, out, 16); break;
      case 3: bcdec_bc3(in, out, 16); break;
      case 4: bcdec_bc4(in, out, 4, is_signed), len = 16; break;
      case 5: bcdec_bc5(in, out, 8, is_signed), len = 32; break;
      /* (Its rows are counted in halves.) */
      case 6: bcdec_bc6h_half(in, out, 12, is_signed), len = 96; break;
      case 7: bcdec_bc7(in, out, 16); break;
      default: return 3;
    }
    fwrite(out, 1, len, stdout);
  }
  return fflush(stdout) == 0 ? 0 : 3;
}
