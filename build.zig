const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{ .preferred_optimize_mode = .fast });
    const strip = b.option(bool, "strip", "Strip debug info (default: true outside Debug)") orelse (optimize != .debug);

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

    const exe = b.addExecutable(.{ .name = "malta", .root_module = root });
    b.installArtifact(exe);

    const run_cmd = b.addRunArtifact(exe);
    run_cmd.step.dependOn(b.getInstallStep());
    run_cmd.addPassthruArgs();
    b.step("run", "Run malta").dependOn(&run_cmd.step);

    const test_mod = b.createModule(.{
        .root_source_file = b.path("src/tests.zig"),
        .target = target,
        .optimize = .debug,
        .link_libc = true,
    });
    test_mod.addOptions("build_options", opts);
    test_mod.addImport("vaxis", vaxis.module("vaxis"));
    const tests = b.addTest(.{ .root_module = test_mod });
    const run_tests = b.addRunArtifact(tests);
    b.step("test", "Run unit tests").dependOn(&run_tests.step);
}
