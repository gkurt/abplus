# What it takes to build, test and look at AB+ on Linux. `linux/run.sh` uses it.
FROM rust:latest
RUN apt-get update && apt-get install -y --no-install-recommends \
    libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 mesa-vulkan-drivers \
    fonts-dejavu-core fonts-liberation libarchive-tools git attr xdg-utils \
    xvfb x11-utils x11-apps xdotool imagemagick openbox poppler-utils \
    dbus-daemon desktop-file-utils shared-mime-info xclip xterm sway grim wl-clipboard wtype xwayland \
    libwebkit2gtk-4.1-dev bubblewrap xdg-dbus-proxy \
    gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-alsa \
    libass-dev libavcodec-dev libavutil-dev ffmpeg libheif1 libheif-plugin-libde265 libheif-plugin-x265 libheif-plugin-dav1d libheif-plugin-aomenc \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt
# Several tests are about files that may not be read or changed, which root always may.
RUN useradd --create-home abp && mkdir /target && chown -R abp /target /usr/local/rustup
USER abp
# /target is a volume, so that a new container starts with what is there.
ENV CARGO_TARGET_DIR=/target CARGO_HOME=/target/cargo ABP_CORE=/abplus/target/linux/libviewcore.a
WORKDIR /abplus
