FROM rust:1.100.1-trixie@sha256:6dcfb310c01d394058c01a3ab1ce8aea6a6c2b837ec4a8d0ce388251d7abcfc5 AS source
WORKDIR /workspace
# Buildx can compile all three targets at once.
ENV CARGO_BUILD_JOBS=3
COPY Cargo.toml Cargo.lock Trunk.toml ./
COPY .cargo/config.toml .cargo/config.toml
COPY crates/ crates/
COPY tools/blep_generator/ tools/blep_generator/
COPY docs/player.md docs/game-library.md docs/configurations.md docs/debugger.md docs/
COPY docs/player-browser.md docs/game-library-browser.md docs/configurations-browser.md docs/
COPY tests/fps/mixed_load_fps/fixtures/program.bin tests/fps/mixed_load_fps/fixtures/program.bin

FROM source AS windows-build
RUN apt-get update \
    && apt-get install -y --no-install-recommends g++-mingw-w64-x86-64-posix python3 \
    && dpkg-query -W binutils-mingw-w64-x86-64 gcc-mingw-w64-x86-64-posix \
        g++-mingw-w64-x86-64-posix mingw-w64-x86-64-dev \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-pc-windows-gnu \
    && rustc -Vv
ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix \
    CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix \
    CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/workspace/target,id=amiga-windows-gnu \
    cargo build --locked --release -p gui --bin amiga-studio --target x86_64-pc-windows-gnu \
    && install -D target/x86_64-pc-windows-gnu/release/amiga-studio.exe /export/windows-x64/amiga-studio.exe
COPY tools/docker/package_windows.py tools/docker/package_windows.py
RUN python3 tools/docker/package_windows.py /export/windows-x64/amiga-studio.exe

FROM source AS web-tools
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3 libudev-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup toolchain install nightly-2026-12-03 --profile minimal \
        --component rust-src --target wasm32-unknown-unknown \
    # tools/web.py selects the unqualified nightly name.
    && ln -s "$(rustc +nightly-2026-12-03 --print sysroot)" \
        "$RUSTUP_HOME/toolchains/nightly-x86_64-unknown-linux-gnu" \
    && rustc +nightly -Vv \
    && curl -fsSL -o /tmp/trunk.tar.gz \
        https://github.com/trunk-rs/trunk/releases/download/v0.22.2/trunk-x86_64-unknown-linux-gnu.tar.gz \
    && echo '26fca8a9952e46cd7d8b8b9a2e2c1786c090fc14b8e10b6678ab4d0f9f1a385f  /tmp/trunk.tar.gz' | sha256sum -c - \
    && tar -xzf /tmp/trunk.tar.gz -C /usr/local/bin trunk \
    && rm /tmp/trunk.tar.gz \
    && trunk --version \
    && install -d -m 1777 /workspace/.agent/tmp /workspace/target
COPY tools/web.py tools/web.py
COPY tests/browser_demo/library/ tests/browser_demo/library/

FROM web-tools AS web-build
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/workspace/target,id=amiga-web \
    python3 tools/web.py build --output /export/web

FROM source AS linux-build
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/workspace/target,id=amiga-linux <<'SH'
mkdir -p /export
binary=target/x86_64-unknown-linux-gnu/release/amiga-studio
if apt-get update \
    && apt-get install -y --no-install-recommends libudev-dev pkg-config \
    && dpkg-query -W libc6 libudev-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustc -Vv \
    && cargo build --locked --release -p gui --bin amiga-studio --target x86_64-unknown-linux-gnu \
    && readelf -h "$binary" | grep -F 'Advanced Micro Devices X86-64' \
    && readelf --program-headers --dynamic --version-info "$binary" \
    && libraries="$(ldd "$binary")" \
    && printf '%s\n' "$libraries" \
    && ! printf '%s\n' "$libraries" | grep -F 'not found' \
    && install -D "$binary" /export/linux-x64/amiga-studio
then
    echo 'Linux x64 build and dependency inspection passed.'
else
    status=$?
    echo "Linux x64 export omitted after an error (status $status). See linux-build output." >&2
fi
SH

FROM scratch AS artifacts
COPY --from=windows-build /export/ /
COPY --from=web-build /export/ /
COPY --from=linux-build /export/ /
