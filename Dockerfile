# auth.nymphilia.com: one program in an image that holds nothing else, no shell either. CI builds
# this for each push and hands it to the server, where /srv/site/bin/image starts it as
# nymphilia/auth:live; see README.md.
FROM rust:1.100.0-alpine3.24@sha256:8d0e82abfdf9a38071e07cabc5afba4ddbe077631a80e4e742a760c38beadc33 AS build
WORKDIR /auth
# The libraries by themselves first: they take the longest, and seldom change.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && touch src/lib.rs && echo 'fn main() {}' > src/main.rs \
  && cargo build --release --locked && rm -r src
COPY migrations ./migrations
COPY public ./public
COPY src ./src
# On Alpine a program holds all it needs. Cargo goes by the files' times, so it has to see new ones.
RUN touch src/lib.rs src/main.rs && cargo build --release --locked && ./target/release/auth help

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /auth/target/release/auth /bin/auth
ENV AUTH_DATA=/data PORT=3000
# This uid owns /srv/auth/data on the server.
USER 1000:1000
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=4s --start-period=5s --start-interval=1s --retries=3 \
  CMD ["/bin/auth", "health"]
CMD ["/bin/auth", "serve"]
