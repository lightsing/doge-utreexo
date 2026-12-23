FROM docker.io/library/rust@sha256:d99f7b31f49909348dc59b51f3c95d1efded1701ffb222f095aaab7de3c4abd8 AS compiler
WORKDIR /work
COPY docker/ docker/
COPY backends/openvm/guest/toolchain.txt backends/openvm/guest/
RUN bash docker/install.sh

FROM compiler AS builder
COPY Cargo.toml Cargo.lock ./
COPY LICENSE-APACHE LICENSE-MIT ./
COPY crates/ crates/
COPY fixtures/ fixtures/
COPY scripts/ scripts/
COPY backends/ backends/
RUN bash docker/build.sh /out/release

FROM scratch AS artifacts
COPY --from=builder /out/release/ /
