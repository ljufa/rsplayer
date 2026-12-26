# docs/ served by nginx, plus one generated HTML file per page (build_pages.mjs).
# Build from the repo root:
#   docker build -f docker/docs-site/Dockerfile .
FROM node:22-alpine AS pages
WORKDIR /build
RUN npm install --no-audit --no-fund --ignore-scripts marked@18.4.4
COPY docker/docs-site/build_pages.mjs .
COPY docs/ docs/
RUN node build_pages.mjs docs

FROM nginx:alpine
COPY docker/docs-site/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=pages /build/docs/ /usr/share/nginx/html/
