# Lumisound bridge (Rust). The runtime image carries only the external CLIs the
# server drives as child processes: yt-dlp (+ deno for YouTube's JS challenge,
# the bgutil PO-token plugin and aria2c), ffmpeg/ffprobe, AtomicParsley and
# fpcalc, plus Demucs (htdemucs) for stem separation and the whisper + MDX vocal models
# Aria Lyrics runs (whisper.cpp itself is linked into the bridge binary). No Python application
# code runs in it; the bridge only spawns these tools.
# deno-jsc-cache (Rust, tools/deno-jsc-cache): stands in for deno for yt-dlp's
# YouTube JS-challenge solver and caches the preprocessed player per player build.
FROM rust:1-bookworm AS jsc
WORKDIR /jsc
COPY tools/deno-jsc-cache ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --release --locked && cargo test --release --locked && cp target/release/deno-jsc-cache /deno-jsc-cache

FROM rust:1-bookworm AS build
# whisper.cpp (Aria Lyrics, linked through whisper-rs) needs CMake + Clang.
RUN apt-get update && apt-get install -y --no-install-recommends cmake clang libclang-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
# Parallel compile jobs (Rust + whisper.cpp); compose can pass a bigger number.
ARG BUILD_JOBS=2
COPY Cargo.toml Cargo.lock ./
COPY bridge bridge
COPY core core
COPY media media
COPY rpc rpc
COPY authweb authweb
COPY tools tools
COPY partyweb partyweb
COPY webplayer webplayer
COPY vendor vendor
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    CARGO_BUILD_JOBS=$BUILD_JOBS CMAKE_BUILD_PARALLEL_LEVEL=$BUILD_JOBS cargo build --release -p lumisound-bridge && cp target/release/lumisound-bridge /lumisound-bridge

FROM python:3.12-slim
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg curl unzip ca-certificates atomicparsley aria2 \
      libchromaprint-tools mesa-va-drivers libsndfile1 \
    && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL https://deno.land/install.sh | DENO_INSTALL=/usr/local sh && test -x /usr/local/bin/deno
# torch/torchaudio pinned: demucs 4.0.1 needs torchaudio's legacy save()
# backend, which 2.3.1 still carries (newer releases need torchcodec).
RUN pip install --no-cache-dir torch==2.3.1 torchaudio==2.3.1 --index-url https://download.pytorch.org/whl/cpu \
    && pip install --no-cache-dir numpy==2.3.3 soundfile demucs==4.0.1
ENV TORCH_HOME=/app/cache/demucs
# The model host's TLS certificate lapsed (2026-11-12), so the checkpoint comes
# from rust/models/ (git-ignored; extract it from a previous bridge image, see
# bridge/TODO.md). get_model then finds it locally and only verifies it.
COPY models/demucs /app/cache/demucs
RUN python -c "from demucs.pretrained import get_model; get_model('htdemucs'); print('htdemucs cached')"
# yt-dlp[default] brings mutagen (thumbnail/metadata embedding into
# Opus/M4A), pycryptodomex, brotli, websockets and certifi.
# --pre: the nightly build. YouTube changes often and fixes land there days
# before a stable release; stable 2026.12.06 crashed on every video with the
# web client ("cannot access local variable 'new_player_ytcfg'"), which made
# every stream 404 until the nightly was installed (2026-12-08).
RUN pip install --no-cache-dir --pre "yt-dlp[default]" yt-dlp-ejs bgutil-ytdlp-pot-provider
# Aria Lyrics speech model (whisper small, multilingual, q5_1 ~190 MB).
RUN mkdir -p /app/models && curl -fsSL -o /app/models/ggml-small-q5_1.bin \
      https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin \
    && test "$(stat -c %s /app/models/ggml-small-q5_1.bin)" -gt 150000000
# Aria Lyrics vocal separation: MDX-Net "Voc_FT" (UVR), run in-process by the
# bridge through ONNX Runtime (bridge/src/vocalsep.rs). Demucs stays for the
# Stems feature and as the fallback if this file is missing.
RUN curl -fsSL -o /app/models/UVR-MDX-NET-Voc_FT.onnx \
      https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Voc_FT.onnx \
    && echo "534b2070fcc7df514b13ef660dc8cbb328679c2374d04354a5c42bb14ecce111  /app/models/UVR-MDX-NET-Voc_FT.onnx" | sha256sum -c -
# ONNX Runtime for that model, loaded by the bridge at run time (the pip wheel
# is built for old glibc; ort's own prebuilt library needs glibc 2.38).
RUN pip install --no-cache-dir "onnxruntime>=1.20" \
    && ln -s "$(python -c 'import glob, os, onnxruntime; print(sorted(glob.glob(os.path.join(os.path.dirname(onnxruntime.__file__), "capi", "libonnxruntime.so*")))[0])')" /usr/local/lib/libonnxruntime.so \
    && test -e /usr/local/lib/libonnxruntime.so
ENV ORT_DYLIB_PATH=/usr/local/lib/libonnxruntime.so
WORKDIR /app
COPY --from=build /lumisound-bridge /usr/local/bin/lumisound-bridge
COPY bridge/schema.sql /app/schema.sql
# yt-dlp's challenge runs go through deno-jsc-cache (1.0 s CPU / ~130 MB instead of
# ~4 s / ~335 MB per lookup once a player is cached; measured 2026-12-18). The
# real deno moves to /usr/local/lib/deno/deno; anything but a solver call is
# passed straight to it. Cache: /root/.cache/deno-jsc-cache (8 players, ~40 MB).
COPY --from=jsc /deno-jsc-cache /usr/local/bin/deno-jsc-cache
RUN mkdir -p /usr/local/lib/deno && mv /usr/local/bin/deno /usr/local/lib/deno/deno \
    && ln -s deno-jsc-cache /usr/local/bin/deno && deno --version | grep -q '^deno '
ENV RUST_LOG=info
EXPOSE 8002
CMD ["lumisound-bridge"]
