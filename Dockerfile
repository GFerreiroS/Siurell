# syntax=docker/dockerfile:1
# Siurell for amd64, arm64 and armv7. The result holds one static program and the web app, nothing else.
FROM --platform=$BUILDPLATFORM rust:1.100-bookworm AS build
ARG TRUNK=0.22.3
RUN apt-get update && apt-get install -y --no-install-recommends python3-pip && rm -rf /var/lib/apt/lists/* \
	&& pip3 install --break-system-packages --no-cache-dir ziglang==0.17.1 cargo-zigbuild==0.25.1 \
	&& rustup target add wasm32-unknown-unknown x86_64-unknown-linux-musl aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf \
	&& curl -fsSL "https://github.com/trunk-rs/trunk/releases/download/v$TRUNK/trunk-$(uname -m)-unknown-linux-gnu.tar.gz" | \
		tar -xz -C /usr/local/bin
WORKDIR /src
# The two tools Trunk would download by itself, with retries: GitHub sometimes cuts the connection.
COPY Cargo.lock /tmp/
RUN machine=$(uname -m) && get="curl -fsSL --retry 8 --retry-all-errors --retry-delay 3" \
	&& bindgen=$(grep -A1 '^name = "wasm-bindgen"$' /tmp/Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p') \
	&& case "$machine" in x86_64) triple=x86_64-unknown-linux-musl ;; *) triple=$machine-unknown-linux-gnu ;; esac \
	&& $get -o /tmp/bindgen.tgz "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/$bindgen/wasm-bindgen-$bindgen-$triple.tar.gz" \
	&& tar -xzf /tmp/bindgen.tgz -C /usr/local/bin --strip-components=1 --wildcards '*/wasm-bindgen' \
	&& $get -o /tmp/binaryen.tgz "https://github.com/WebAssembly/binaryen/releases/download/version_123/binaryen-version_123-$machine-linux.tar.gz" \
	&& tar -xzf /tmp/binaryen.tgz -C /usr/local --strip-components=1 --wildcards '*/bin/wasm-opt' '*/lib*' \
	&& rm /tmp/*.tgz
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target,id=web \
	cd crates/web && trunk build --release \
	&& find ../../dist -type f \( -name '*.js' -o -name '*.wasm' -o -name '*.css' \) -exec gzip -9kf {} +
ARG TARGETPLATFORM
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target,id=server-$TARGETPLATFORM \
	case "$TARGETPLATFORM" in \
	linux/amd64) target=x86_64-unknown-linux-musl ;; \
	linux/arm64) target=aarch64-unknown-linux-musl ;; \
	linux/arm/v7) target=armv7-unknown-linux-musleabihf ;; \
	*) echo "Siurell isn't built for $TARGETPLATFORM" >&2; exit 1 ;; \
	esac \
	&& cargo zigbuild --release -p siurell-server --target "$target" \
	&& install -D "target/$target/release/siurell" /out/usr/bin/siurell \
	&& mkdir -p /out/data /out/usr/share/siurell /out/tmp && cp -r dist /out/usr/share/siurell/web \
	&& cp LICENSE CREDITS.md /out/usr/share/siurell/

FROM scratch
COPY --from=build /out /
ENV SIURELL_DATA_DIR=/data SIURELL_LISTEN=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s CMD ["/usr/bin/siurell", "health"]
LABEL org.opencontainers.image.title=Siurell org.opencontainers.image.licenses=AGPL-3.0-or-later
ENTRYPOINT ["/usr/bin/siurell"]
