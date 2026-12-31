const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize: std.builtin.Optimize = b.option(std.builtin.Optimize, "optimize", "Prioritize performance, safety, or binary size") orelse
        if (b.option(bool, "release", "Optimize for end users") orelse (b.graph.release_mode != .off))
            switch (b.graph.release_mode) {
                .small => .ReleaseSmall,
                .fast => .ReleaseFast,
                .off, .any, .safe => .ReleaseSafe,
            }
        else
            .Debug;
    const strip = b.option(bool, "strip", "Strip debug info (default: true outside Debug)") orelse (optimize != .debug);
    const use_llvm = b.option(bool, "llvm", "Use the LLVM backend (default: off in Debug)") orelse (optimize != .debug);

    const opts = b.addOptions();
    opts.addOption([]const u8, "version", "0.1.0");

    const root = b.createModule(.{
        .root_source_file = b.path("src/main.zig"),
        .target = target,
        .optimize = optimize,
        .strip = strip,
        .link_libc = true,
    });
    root.addOptions("build_options", opts);
    const vaxis = b.dependency("vaxis", .{ .target = target, .optimize = optimize });
    root.addImport("vaxis", vaxis.module("vaxis"));

    const exe = b.addExecutable(.{ .name = "mt", .root_module = root, .use_llvm = use_llvm });
    b.installArtifact(exe);
    b.getInstallStep().dependOn(&b.addInstallArtifact(exe, .{ .dest_sub_path = "malta" }).step);

    const run_cmd = b.addRunArtifact(exe);
    run_cmd.step.dependOn(b.getInstallStep());
    run_cmd.addPassthruArgs();
    b.step("run", "Run mt").dependOn(&run_cmd.step);

    const test_mod = b.createModule(.{
        .root_source_file = b.path("src/main.zig"),
        .target = target,
        .optimize = .debug,
        .link_libc = true,
    });
    test_mod.addOptions("build_options", opts);
    test_mod.addImport("vaxis", vaxis.module("vaxis"));
    const tests = b.addTest(.{ .root_module = test_mod, .use_llvm = false });
    const run_tests = b.addRunArtifact(tests);
    const test_step = b.step("test", "Run unit tests and the end-to-end checks");
    test_step.dependOn(&run_tests.step);

    const harness = b.addRunArtifact(b.addExecutable(.{ .name = "harness", .root_module = b.createModule(.{
        .root_source_file = b.path("tests/harness.zig"),
        .target = target,
        .optimize = .debug,
    }) }));
    harness.addArtifactArg(exe);
    harness.has_side_effects = true;
    const e2e = b.step("e2e", "Run mt against a fake nix, nixos-rebuild, flatpak and sudo");
    e2e.dependOn(&harness.step);
    test_step.dependOn(e2e);
}
