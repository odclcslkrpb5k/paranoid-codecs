# Build and check environment (TC-9, docs/plan.md §5): a workstation needs only Docker.
#
# Every input is pinned: the base image by digest, apt by a dated snapshot, rustup and the
# prebuilt check tools by sha256. The base, snapshot, rustup and tool pins are the ones Mainsheet,
# Cartouche and Jackstay verified on this host. ./dev tags the image by a hash of this file and
# rust-toolchain.toml. The conformance references (libjpeg-turbo's djpeg, libpng, giflib, libtiff) run here,
# on images the tests make and committed fixtures only: never on fuzz output or untrusted files.
FROM ubuntu:26.04@sha256:c098726dd9b9733f3e885f8de0ef375206a311b0a317eadc40d347b1115fb944

# Every artifact of this image is this project's: the label marks the image (and its containers),
# and each RUN starts with `: paranoid-codecs-dev` so its build-cache records are ours alone (no other
# project's identical RUN line shares them). tools/docker-clean removes the obsolete ones.
LABEL org.odclcslkrpb5k.paranoid-codecs.image=dev

ARG APT_SNAPSHOT=20261020T000000Z
ARG RUSTUP_VERSION=1.29.2
ARG RUSTUP_SHA256=5be191e8c70a5007074254cb74d78dbfdd25cd5a61c27de7b8e5410122ec24f4

# The snapshot service is HTTPS-only and the base image has no CA certificates, so those come
# from the live archive first. --error-on=any: apt-get update otherwise exits 0 on a failed index.
# - build: build-essential pkg-config curl git jq
# - gate: shellcheck
# - conformance: libjpeg-turbo-progs (djpeg, cjpeg, jpegtran: the reference decoder, and the
#   encoder that makes the fixtures); libpng-dev, libgif-dev, libtiff-dev and libexpat1-dev
#   (libpng, giflib, libtiff and expat, which the conformance tests compile small reference
#   programs against: tools/reference); libharfbuzz-bin (hb-shape, which paranoid-font's tests
#   compare its shaping with); libwebp-dev and webp (libwebp, and cwebp, gif2webp and webpmux, which
#   make the files paranoid-webp's tests read); netpbm (the reference of paranoid-pnm's tests) and
#   icoutils (icotool, that of paranoid-ico's)
# - speed: valgrind (callgrind counts instructions exactly, in a container, with no perf access)
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any \
 && apt-get install -y --no-install-recommends ca-certificates \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" \
      build-essential pkg-config curl git jq shellcheck libjpeg-turbo-progs valgrind \
      libpng-dev libgif-dev libtiff-dev libexpat1-dev libharfbuzz-bin libwebp-dev webp \
      netpbm icoutils \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
COPY rust-toolchain.toml /tmp/toolchain/rust-toolchain.toml
RUN : paranoid-codecs-dev \
 && curl -fsSL -o /tmp/rustup-init \
      "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
 && echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum -c - \
 && chmod +x /tmp/rustup-init \
 && /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain none \
 && cd /tmp/toolchain && rustup toolchain install \
 && rustup default "$(rustup show active-toolchain | cut -d' ' -f1)" && rustup show active-toolchain \
 && rm -rf /tmp/rustup-init /tmp/toolchain \
 && chmod -R a+rX /opt/rustup /opt/cargo

# Prebuilt check tools, pinned by sha256: a Substitute for `cargo install`, minutes faster.
RUN : paranoid-codecs-dev \
 && cd /tmp \
 && curl -fsSL -o deny.tgz https://github.com/EmbarkStudios/cargo-deny/releases/download/0.20.2/cargo-deny-0.20.2-x86_64-unknown-linux-musl.tar.gz \
 && echo "9f12ed4c49936e09b48bf862b595cde2fe64fcbd9d74dfacac6131ca824c8d5f  deny.tgz" | sha256sum -c - \
 && tar xzf deny.tgz --strip-components=1 -C /usr/local/bin cargo-deny-0.20.2-x86_64-unknown-linux-musl/cargo-deny \
 && curl -fsSL -o nextest.tgz https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.146/cargo-nextest-0.9.146-x86_64-unknown-linux-gnu.tar.gz \
 && echo "682c21b777c333e96fd532e114d3a5a894e0729ab88d94c0a9f20f8419695428  nextest.tgz" | sha256sum -c - \
 && tar xzf nextest.tgz -C /usr/local/bin cargo-nextest \
 && curl -fsSL -o mutants.tgz https://github.com/sourcefrog/cargo-mutants/releases/download/v27.1.0/cargo-mutants-x86_64-unknown-linux-gnu.tar.gz \
 && echo "dfe6dc37d0342c891d2829b5a695aa57c2d0edecef7e7d0399a30cc6e206411e  mutants.tgz" | sha256sum -c - \
 && tar xzf mutants.tgz -C /usr/local/bin cargo-mutants \
 && rm -f deny.tgz nextest.tgz mutants.tgz \
 && cargo deny --version && cargo nextest --version && cargo mutants --version

# resvg's test drawings and its pictures of them (MIT or Apache-2.0), which paranoid-svg's tests
# compare with (crates/svg/tests/suite.rs): fetched by commit, which git checks them against.
ARG RESVG_COMMIT=b923c756ac3fbbbac9d456a1485bdd8158438b7f
RUN : paranoid-codecs-dev \
 && git init --quiet /tmp/resvg \
 && git -C /tmp/resvg fetch --quiet --depth 1 --filter=blob:none \
      https://github.com/linebender/resvg "${RESVG_COMMIT}" \
 && git -C /tmp/resvg sparse-checkout set --no-cone /crates/resvg/tests/tests /crates/resvg/tests/fonts \
      /crates/resvg/tests/resources \
 && git -C /tmp/resvg checkout --quiet FETCH_HEAD \
 && mv /tmp/resvg/crates/resvg/tests/tests /opt/resvg-tests \
 && mv /tmp/resvg/crates/resvg/tests/fonts /opt/resvg-fonts \
 && mv /tmp/resvg/crates/resvg/tests/resources /opt/resvg-resources \
 && chmod -R a+rX /opt/resvg-tests /opt/resvg-fonts /opt/resvg-resources \
 && rm -rf /tmp/resvg

# libwebp's own test files, which paranoid-webp's tests read: fetched by commit, and not kept in this
# repository (they come without a licence of their own).
ARG WEBP_TESTS_COMMIT=06ddd96e276c2c638a72d39d3c0f340afd61978c
RUN : paranoid-codecs-dev \
 && git init --quiet /tmp/webp \
 && git -C /tmp/webp fetch --quiet --depth 1 \
      https://chromium.googlesource.com/webm/libwebp-test-data "${WEBP_TESTS_COMMIT}" \
 && git -C /tmp/webp checkout --quiet FETCH_HEAD \
 && mkdir /opt/webp-tests \
 && mv /tmp/webp/*.webp /opt/webp-tests/ \
 && chmod -R a+rX /opt/webp-tests \
 && rm -rf /tmp/webp

# QOI's own encoder and decoder (MIT), the reference of paranoid-qoi's tests: one header, by commit.
RUN : paranoid-codecs-dev \
 && mkdir /opt/qoi \
 && curl -fsSL -o /opt/qoi/qoi.h https://raw.githubusercontent.com/phoboslab/qoi/ffb2d2cb74a1de60819b21b939f7209aa53e91c1/qoi.h \
 && echo "7de6fca1a285b1c20d38f2723dec8b774eb9f144edb9710800a95feeea09375a  /opt/qoi/qoi.h" | sha256sum -c - \
 && chmod -R a+rX /opt/qoi

# stb_image (public domain or MIT), the reference of paranoid-tga's and paranoid-bmp's tests; and BMP Suite
# (its files are in the public domain, the program that writes them GPL-3: it runs here only), which
# paranoid-bmp's tests read. Both by commit.
ARG STB_COMMIT=21866938dc8288aec83f31bb02e655a0d3847cd7
ARG BMPSUITE_COMMIT=555e43af40c330249234279b6d2bc6162370a2f0
RUN : paranoid-codecs-dev \
 && for one in "nothings/stb ${STB_COMMIT} /opt/stb" "jsummers/bmpsuite ${BMPSUITE_COMMIT} /opt/bmpsuite"; do \
      set -- $one \
      && git init --quiet "$3" \
      && git -C "$3" fetch --quiet --depth 1 "https://github.com/$1" "$2" \
      && git -C "$3" checkout --quiet FETCH_HEAD \
      && rm -rf "$3/.git" || exit 1; \
    done \
 && make --silent -C /opt/bmpsuite \
 && chmod -R a+rX /opt/stb /opt/bmpsuite

# Unicode's own tests of the bidirectional algorithm and of line breaking (Unicode licence), for paranoid-unicode.
RUN : paranoid-codecs-dev \
 && mkdir /opt/unicode \
 && curl -fsSL -o /opt/unicode/BidiCharacterTest.txt https://www.unicode.org/Public/15.0.0/ucd/BidiCharacterTest.txt \
 && echo "3c423c301f7b8dc41b879062cbf01fd1b4ec2ea4826e20d276c44b52129a01b6  /opt/unicode/BidiCharacterTest.txt" | sha256sum -c - \
 && curl -fsSL -o /opt/unicode/LineBreakTest.txt https://www.unicode.org/Public/15.0.0/ucd/auxiliary/LineBreakTest.txt \
 && echo "371bde4052aa593b108684ae292d8ea2dbb93c19990e0cdf416fa7239557aac3  /opt/unicode/LineBreakTest.txt" | sha256sum -c - \
 && chmod -R a+rX /opt/unicode

# The standard's own gate tools (docs/tool-reviews.md), built from a reviewed commit: the
# planted-bug runner, the panic inventory and the small checks. The gate refuses a commit here with
# no review on record.
ARG PARANOID_TOOLS_REV=f31d654d15c6448bcf231029877a9b433fef4e81
RUN : paranoid-codecs-dev \
 && cargo install --quiet --locked --root /usr/local \
      --git https://github.com/odclcslkrpb5k/paranoid-typescript --rev "${PARANOID_TOOLS_REV}" \
      prove-checks panic-sites rust-checks \
 && rm -rf /opt/cargo/registry /opt/cargo/git

# FFmpeg (LGPL and GPL; run here only), the reference of paranoid-mpeg2's and paranoid-h264's tests, which also makes some of the films they read. A step
# of its own, as it brings some 290 MB with it.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" ffmpeg \
 && rm -rf /var/lib/apt/lists/*

# Fuzzing (TS-16): cargo-fuzz built at an exact version with its own lockfile, and one pinned
# nightly used only by it (libFuzzer needs -Z flags).
ARG FUZZ_NIGHTLY=nightly-2026-12-15
RUN : paranoid-codecs-dev \
 && cargo install --locked --root /opt/cargo cargo-fuzz@0.13.2 \
 && rustup toolchain install "${FUZZ_NIGHTLY}" --profile minimal \
 && rm -rf /opt/cargo/registry /opt/cargo/git \
 && chmod -R a+rX /opt/rustup /opt/cargo \
 && cargo fuzz --version
ENV FUZZ_NIGHTLY=${FUZZ_NIGHTLY}

# Fonts of the scripts of India (Open Font Licence; Gargi: GPL 2 or later), which
# paranoid-font's tests set text in, as HarfBuzz does. Here at the end: no other layer needs them.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" \
      fonts-noto-core fonts-gargi fonts-lohit-deva fonts-lohit-beng-bengali fonts-lohit-guru \
      fonts-lohit-gujr fonts-lohit-orya fonts-lohit-taml fonts-lohit-telu fonts-lohit-knda \
      fonts-lohit-mlym \
 && rm -rf /var/lib/apt/lists/*

# Raw files of seven cameras (public domain, CC0, from raw.pixls.us), which paranoid-raw's tests read.
# (No heredoc: Docker's old builder, used where buildx is missing, drops its lines and says nothing.)
RUN : paranoid-codecs-dev \
 && mkdir /opt/raw && cd /opt/raw \
 && for one in \
      "a35ebb2fbec929daa5beb20d1ce5c15a8aac7b1a7a231455387f3df8a7442e07 arw https://raw.pixls.us/getfile.php/1582/nice/Sony%20-%20ILCE-7S%20-%2014bit%2014bit%20compressed%20%283:2%29.ARW" \
      "ba644e7dd2abe74eca260e67f0206ff113bf0f62e710f8130611e964d6be5bf1 cr2 https://raw.pixls.us/getfile.php/2102/nice/Canon%20-%20EOS%2040D%20-%20sRAW2%20%28sRAW%29%20%283:2%29.CR2" \
      "7e1a5d84297a52853b0bbe5a5c03a5d4f5b93e00b7020271523240f9cabfe50e cr3 https://raw.pixls.us/getfile.php/8964/nice/Canon%20-%20EOS%20R6%20Mark%20III%20-%20CRAW%20%283:2%29.CR3" \
      "f39be5acf14057ce04527fd8d0574e57ec8ed5fed082d7bfaff763075a44ee8a crw https://raw.pixls.us/getfile.php/2073/nice/Canon%20-%20PowerShot%20G1%20-%20RAW%20%284:3%29.crw" \
      "1d77dcc6cdb839b10c1948f0b4471984ab48cf15e973fb77520584cee72b603e dng https://raw.pixls.us/getfile.php/2204/nice/Canon%20-%20EOS%205D%20Mark%20III%20-%2014bit%2014bit%20%282.3471882640587%29.dng" \
      "dabd5e74521a6980156be9fd4b88d0c37b0fe4d0e0e6f5c12db8cffff1b76297 raf https://raw.pixls.us/getfile.php/2726/nice/Fujifilm%20-%20FinePix%20S5000%20-%204:3.RAF" \
      "d142a23aca836053ed53e9ce3cb3ed2d434541d734d71a94a6eefadcd08bd31b rw2 https://raw.pixls.us/getfile.php/7008/nice/Panasonic%20-%20DMC-LX7%20-%201:1.RW2" \
    ; do \
      set -- $one \
      && curl -fsSL --retry 3 -o "$2" "$3" && echo "$1  $2" | sha256sum -c - || exit 1; \
    done \
 && chmod -R a+rX /opt/raw

# OpenEXR's own library: the reference of paranoid-exr's tests, and the encoder that makes their files.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" libopenexr-dev \
 && rm -rf /var/lib/apt/lists/*

# bcdec (public domain or MIT): the reference of paranoid-dds's tests, a header fetched by commit.
RUN : paranoid-codecs-dev \
 && mkdir /opt/bcdec && cd /opt/bcdec \
 && curl -fsSL --retry 3 -O \
      https://raw.githubusercontent.com/iOrange/bcdec/80859ed3b7afb1c527a2a99d70c61457bea72d0c/bcdec.h \
 && echo "134520764d96f70a27db814173616c89ad85db95fbd3328417c7a8c77e7ca189  bcdec.h" | sha256sum -c - \
 && chmod -R a+rX /opt/bcdec

# dav1d (BSD), the reference of paranoid-av1's tests; and aomenc and libavif's tools (BSD), which make their files and are the
# reference of paranoid-avif's.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" libdav1d-dev libavif-bin libavif-dev aom-tools \
 && rm -rf /var/lib/apt/lists/*

# For HEVC and HEIC: x265 (GPL), which makes streams, libde265 (LGPL), the reference of what is in them, and libheif's tools
# (LGPL), which make files with both and read them. Tests run them; nothing of them is copied or linked into a crate.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" x265 libde265-dev libheif-examples \
      libheif-plugin-x265 libheif-plugin-libde265 \
 && rm -rf /var/lib/apt/lists/*

# libjxl (BSD), the reference of paranoid-jxl's tests, and its cjxl, which makes most of their files.
RUN : paranoid-codecs-dev \
 && apt-get update --error-on=any --snapshot "${APT_SNAPSHOT}" \
 && apt-get install -y --no-install-recommends --snapshot "${APT_SNAPSHOT}" libjxl-dev libjxl-tools \
 && rm -rf /var/lib/apt/lists/*

# JPEG XL's conformance files, which paranoid-jxl's tests read, for what cjxl does not make: fetched by commit, which git checks
# them against, and not kept in this repository (their pictures come under several licences).
ARG JXL_CONFORMANCE_COMMIT=b1d0f990b03e57bf6d137c365cd5dc8b470b9191
RUN : paranoid-codecs-dev \
 && git init --quiet /tmp/jxl \
 && git -C /tmp/jxl fetch --quiet --depth 1 --filter=blob:none \
      https://github.com/libjxl/conformance "${JXL_CONFORMANCE_COMMIT}" \
 && git -C /tmp/jxl sparse-checkout set --no-cone '/testcases/*/input.jxl' \
 && git -C /tmp/jxl checkout --quiet FETCH_HEAD \
 && mv /tmp/jxl/testcases /opt/jxl-tests \
 && chmod -R a+rX /opt/jxl-tests \
 && rm -rf /tmp/jxl

# Per-run caches live in the bind-mounted tree (gitignored), so the container runs as the host
# user and nothing is shared between copies of the tree (TS-8).
ENV CODECS_DEV_CONTAINER=1 CARGO_HOME=/work/.cache/cargo
WORKDIR /work
