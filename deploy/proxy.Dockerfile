# The proxy as an ordinary user. The official image, because the ready-made
# unprivileged one is several security releases of nginx behind. The slim one has
# neither curl nor the image and XML libraries, which nothing here uses.
FROM nginx:1.30.9-alpine-slim@sha256:2192246648c6f5e77d39051cc572201eca0eb006a4bad0347eeab4768415b682
# The corrections of Alpine that are newer than the image.
RUN apk upgrade --no-cache
# A new volume takes the owner of the folder that it covers.
RUN mkdir -p /var/cache/nginx && chown 101:101 /var/cache/nginx
USER 101:101
