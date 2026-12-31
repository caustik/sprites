FROM rust:1-bookworm AS build
WORKDIR /sprites
COPY . .
RUN cargo build --locked --release -p sprites-relay --bin sprites-relay

FROM debian:bookworm-slim
COPY --from=build /sprites/target/release/sprites-relay /usr/local/bin/
USER 10001
CMD ["sprites-relay", "--hosted"]
