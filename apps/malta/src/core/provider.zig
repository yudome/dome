const std = @import("std");
const flatpak = @import("flatpak.zig");

pub const Provider = enum {
    repo,
    aur,
    flatpak,
    appimage,
    deb,
    rpm,
    file,

    pub fn label(self: Provider) []const u8 {
        return switch (self) {
            .repo => "pacman",
            .aur => "AUR",
            .flatpak => "Flathub",
            .appimage => "AppImage",
            .deb => "deb",
            .rpm => "rpm",
            .file => "local file",
        };
    }
};

pub fn detect(name: []const u8, in_repo: bool, provides: bool) Provider {
    if (in_repo or provides) return .repo;
    if (flatpak.looksLikeAppId(name)) return .flatpak;
    return .aur;
}

test detect {
    try std.testing.expectEqual(Provider.repo, detect("firefox", true, false));
    try std.testing.expectEqual(Provider.repo, detect("sh", false, true));
    try std.testing.expectEqual(Provider.flatpak, detect("org.gimp.GIMP", false, false));
    try std.testing.expectEqual(Provider.aur, detect("paru-bin", false, false));
}
