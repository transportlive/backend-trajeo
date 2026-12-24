# The proxy as an ordinary user. The official image, because the ready-made
# unprivileged one is several security releases of nginx behind. The slim one has
# neither curl nor the image and XML libraries, which nothing here uses.
FROM nginx:1.31.0-alpine-slim@sha256:241b0d0fe06250e026e7a35a008d022c9a1d3bec19442d65cc33b84d0b5dd64d
# The corrections of Alpine that are newer than the image.
RUN apk upgrade --no-cache
# A new volume takes the owner of the folder that it covers.
RUN mkdir -p /var/cache/nginx && chown 101:101 /var/cache/nginx
USER 101:101
