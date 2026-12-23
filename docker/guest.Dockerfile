FROM docker.io/library/rust@sha256:d99f7b31f49909348dc59b51f3c95d1efded1701ffb222f095aaab7de3c4abd8 AS compiler
WORKDIR /work
COPY backends/openvm/guest/toolchain.txt backends/openvm/guest/
RUN rustup toolchain install "$(cat backends/openvm/guest/toolchain.txt)" --profile minimal --component rust-src --no-self-update
COPY LICENSE-APACHE LICENSE-MIT ./
COPY docker/guest.sh docker/guest.Dockerfile docker/
COPY crates/core/ crates/core/
COPY backends/openvm/guest/ backends/openvm/guest/
RUN bash docker/guest.sh /out/openvm

FROM scratch AS artifacts
COPY --from=compiler /out/openvm/ /
