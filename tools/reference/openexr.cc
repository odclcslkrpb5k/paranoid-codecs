// The conformance reference of paranoid-exr: OpenEXR. Test code: it runs in the build container, on files it
// made itself and those the tests make.
//   openexr read < FILE          "WIDTH HEIGHT\n" of the data window, then R, G, B and A of each pixel, floats
//   openexr write SPEC > FILE    a made picture; SPEC is: packing width height left top tile kinds channels
//                                (tile 0: none; kinds: h, f or u for each channel, or l, a half whose numbers
//                                are in proportion to what is seen; channels: names, by commas)
//   openexr sparse SPEC > FILE   the same as RGB, stored as how light it is, and colours at a quarter of places
#include <ImfChannelList.h>
#include <ImfFrameBuffer.h>
#include <ImfHeader.h>
#include <ImfInputFile.h>
#include <ImfIO.h>
#include <ImfOutputFile.h>
#include <ImfRgbaFile.h>
#include <ImfTiledOutputFile.h>
#include <half.h>

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <stdexcept>
#include <iostream>
#include <iterator>
#include <sstream>
#include <string>
#include <vector>

using namespace OPENEXR_IMF_NAMESPACE;
using IMATH_NAMESPACE::Box2i;
using IMATH_NAMESPACE::V2i;

struct In : IStream {
  std::string all;
  size_t at = 0;
  explicit In(std::string data) : IStream("in"), all(std::move(data)) {}
  bool read(char c[], int n) override {
    if (at + n > all.size()) throw std::runtime_error("cut short");
    memcpy(c, all.data() + at, n);
    at += n;
    return at < all.size();
  }
  uint64_t tellg() override { return at; }
  void seekg(uint64_t to) override { at = to; }
};

struct Out : OStream {
  std::string all;
  size_t at = 0;
  Out() : OStream("out") {}
  void write(const char c[], int n) override {
    if (all.size() < at + n) all.resize(at + n);
    memcpy(&all[at], c, n);
    at += n;
  }
  uint64_t tellp() override { return at; }
  void seekp(uint64_t to) override { at = to; }
};

static int read() {
  In in(std::string(std::istreambuf_iterator<char>(std::cin), {}));
  std::vector<float> out;
  Box2i window;
  {
    InputFile file(in);
    window = file.header().dataWindow();
    const ChannelList &channels = file.header().channels();
    const size_t width = window.max.x - window.min.x + 1, height = window.max.y - window.min.y + 1;
    out.resize(width * height * 4);
    if (!channels.findChannel("RY")) {
      char *base = reinterpret_cast<char *>(out.data()) -
                   (window.min.x + window.min.y * static_cast<ptrdiff_t>(width)) * 16;
      FrameBuffer frame;
      const bool grey = channels.findChannel("Y") != nullptr;
      const char *names[4] = {grey ? "Y" : "R", "G", "B", "A"};
      for (int i = 0; i < 4; i++)
        frame.insert(names[i], Slice(FLOAT, base + i * 4, 16, 16 * width, 1, 1, i == 3 ? 1.0 : 0.0));
      file.setFrameBuffer(frame);
      file.readPixels(window.min.y, window.max.y);
      if (grey)
        for (size_t i = 0; i < width * height; i++) out[i * 4 + 1] = out[i * 4 + 2] = out[i * 4];
    }
    if (channels.findChannel("RY")) {
      in.seekg(0);
      RgbaInputFile rgba(in);
      std::vector<Rgba> pixels(width * height);
      rgba.setFrameBuffer(pixels.data() - window.min.x - window.min.y * static_cast<ptrdiff_t>(width), 1, width);
      rgba.readPixels(window.min.y, window.max.y);
      for (size_t i = 0; i < pixels.size(); i++) {
        out[i * 4] = pixels[i].r;
        out[i * 4 + 1] = pixels[i].g;
        out[i * 4 + 2] = pixels[i].b;
        out[i * 4 + 3] = pixels[i].a;
      }
    }
  }
  printf("%d %d\n", window.max.x - window.min.x + 1, window.max.y - window.min.y + 1);
  fwrite(out.data(), 4, out.size(), stdout);
  return fflush(stdout) == 0 ? 0 : 3;
}

static int write(const char *text) {
  std::istringstream spec(text);
  int packing, width, height, left, top, tile;
  std::string kinds, names;
  spec >> packing >> width >> height >> left >> top >> tile >> kinds >> names;
  const Box2i window(V2i(left, top), V2i(left + width - 1, top + height - 1));
  Header header(window, window);
  header.compression() = static_cast<Compression>(packing);
  if (tile) header.setTileDescription(TileDescription(tile, tile, ONE_LEVEL));
  std::vector<std::vector<uint32_t>> all;
  std::istringstream list(names);
  FrameBuffer frame;
  std::string name;
  uint32_t v = 0x9E3779B9;
  for (size_t which = 0; std::getline(list, name, ','); which++) {
    const char kind = kinds[which % kinds.size()];
    const PixelType type = kind == 'h' || kind == 'l' ? HALF : kind == 'f' ? FLOAT : UINT;
    header.channels().insert(name, Channel(type, 1, 1, kind == 'l'));
    std::vector<uint32_t> own(static_cast<size_t>(width) * height);
    for (int y = 0; y < height; y++)
      for (int x = 0; x < width; x++) {
        v ^= v << 13, v ^= v >> 17, v ^= v << 5;
        // Smooth and rough by turns, flat in places, and some very bright.
        float light = 0.5f + 0.5f * std::sin(x * 0.07f + which) * std::cos(y * 0.05f);
        if ((x / 16 + y / 16) % 3 == 0) light = (v >> 8) / 16777216.0f;
        if ((x / 16 + y / 16) % 5 == 0) light = 0.25f;
        if (v % 97 == 0) light *= 40;
        uint32_t &slot = own[static_cast<size_t>(y) * width + x];
        if (kind == 'h' || kind == 'l') slot = half(light).bits();
        if (kind == 'f') memcpy(&slot, &light, 4);
        if (kind == 'u') slot = static_cast<uint32_t>(light * 1000);
      }
    all.push_back(std::move(own));
    char *base = reinterpret_cast<char *>(all.back().data()) - (left + top * static_cast<ptrdiff_t>(width)) * 4;
    frame.insert(name, Slice(type, base, 4, 4 * static_cast<size_t>(width)));
  }
  Out out;
  if (tile) {
    // (Closed before what it wrote is taken: only then is it whole.)
    TiledOutputFile file(out, header);
    file.setFrameBuffer(frame);
    file.writeTiles(0, file.numXTiles() - 1, 0, file.numYTiles() - 1);
  } else {
    OutputFile file(out, header);
    file.setFrameBuffer(frame);
    file.writePixels(height);
  }
  fwrite(out.all.data(), 1, out.all.size(), stdout);
  return fflush(stdout) == 0 ? 0 : 3;
}

static int sparse(const char *text) {
  std::istringstream spec(text);
  int packing, width, height, left, top;
  spec >> packing >> width >> height >> left >> top;
  const Box2i window(V2i(left, top), V2i(left + width - 1, top + height - 1));
  std::vector<Rgba> pixels(static_cast<size_t>(width) * height);
  for (int y = 0; y < height; y++)
    for (int x = 0; x < width; x++) {
      const float light = 0.5f + 0.4f * std::sin(x * 0.03f) * std::cos(y * 0.02f);
      pixels[static_cast<size_t>(y) * width + x] =
          Rgba(light, light * (0.5f + 0.4f * std::cos(x * 0.02f)), 0.3f + 0.2f * std::sin(y * 0.03f), 1.0f);
    }
  Out out;
  {
    RgbaOutputFile file(out, Header(window, window, 1, IMATH_NAMESPACE::V2f(0, 0), 1, INCREASING_Y,
                                    static_cast<Compression>(packing)), WRITE_YC);
    file.setFrameBuffer(pixels.data() - left - top * static_cast<ptrdiff_t>(width), 1, width);
    file.writePixels(height);
  }
  fwrite(out.all.data(), 1, out.all.size(), stdout);
  return fflush(stdout) == 0 ? 0 : 3;
}

int main(int argc, char **argv) {
  try {
    if (argc == 2 && !strcmp(argv[1], "read")) return read();
    if (argc == 3 && !strcmp(argv[1], "write")) return write(argv[2]);
    if (argc == 3 && !strcmp(argv[1], "sparse")) return sparse(argv[2]);
  } catch (const std::exception &why) {
    fprintf(stderr, "%s\n", why.what());
    return 2;
  }
  return 3;
}
