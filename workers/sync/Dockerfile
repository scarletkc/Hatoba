# The self-hosted sync server: the Worker's code on Node, with SQLite in place of D1.
# Build from this directory: docker build -t hatoba-sync .

# Bundling gives the same JavaScript on every platform, so it runs once, on the build machine.
FROM --platform=$BUILDPLATFORM node:26-alpine AS build
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts
COPY tsconfig.json ./
COPY src src
COPY node node
RUN npm run build:server && mkdir -p /out/data

# No RUN step here, so images for other platforms build without emulating them.
FROM node:26-alpine
ENV NODE_ENV=production PORT=8080 DATABASE_PATH=/data/hatoba-sync.db
WORKDIR /app
COPY --from=build /src/dist/server.mjs dist/server.mjs
COPY migrations migrations
COPY --from=build --chown=node:node /out/data /data
USER node
VOLUME /data
EXPOSE 8080
HEALTHCHECK CMD wget -q -O /dev/null "http://127.0.0.1:${PORT}/v1/health" || exit 1
CMD ["node", "--disable-warning=ExperimentalWarning", "dist/server.mjs"]
