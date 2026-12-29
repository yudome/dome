FROM archlinux:base-devel@sha256:b24d40a3edadc14246e3a45f250e92e4f3b64a2ba56d0ba9af91e22e3f5f9dd8

RUN printf 'Server = https://archive.archlinux.org/repos/2026/12/21/$repo/os/$arch\n' > /etc/pacman.d/mirrorlist \
 && pacman -Syyuu --noconfirm \
    base-devel git curl pkgconf libsystemd polkit glib2 mesa vulkan-swrast wayland wayland-protocols \
    pipewire libjpeg-turbo libwebp ffmpeg libghostty-vt freetype2 fontconfig libpng libxkbcommon luajit zsh \
    sdl3 mpv gstreamer gst-plugins-base lld python rsync zstd \
 && pacman -Scc --noconfirm

COPY tools/launcher /opt/dome/launcher
COPY build/image/install.py /opt/dome/install.py
RUN python3 /opt/dome/install.py && rm -rf /root/.cache /opt/dome/install.py /opt/dome/launcher

ENV PATH=/opt/dome/rust/bin:/opt/dome/zig:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
