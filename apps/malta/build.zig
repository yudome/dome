const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize: std.builtin.Optimize = b.option(std.builtin.Optimize, "optimize", "Prioritize performance, safety, or binary size") orelse
        if (b.option(bool, "release", "Optimize for end users") orelse (b.graph.release_mode != .off))
            switch (b.graph.release_mode) {
                .safe => .ReleaseSafe,
                .small => .ReleaseSmall,
                .off, .any, .fast => .ReleaseFast,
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
        .root_source_file = b.path("src/tests.zig"),
        .target = target,
        .optimize = .debug,
        .link_libc = true,
    });
    test_mod.addOptions("build_options", opts);
    test_mod.addImport("vaxis", vaxis.module("vaxis"));
    const tests = b.addTest(.{ .name = "malta-tests", .root_module = test_mod, .use_llvm = false });
    const run_tests = b.addRunArtifact(tests);
    b.step("test", "Run unit tests").dependOn(&run_tests.step);
    b.step("test-bin", "Build the unit tests without running them").dependOn(&b.addInstallArtifact(tests, .{}).step);

    const musl = b.resolveTargetQuery(.{ .cpu_arch = .x86_64, .os_tag = .linux, .abi = .musl });

    const e2e_mod = b.createModule(.{ .root_source_file = b.path("src/main.zig"), .target = musl, .optimize = .ReleaseSmall, .strip = true, .link_libc = true });
    e2e_mod.addOptions("build_options", opts);
    e2e_mod.addImport("vaxis", b.dependency("vaxis", .{ .target = musl, .optimize = .ReleaseSmall }).module("vaxis"));
    const e2e_malta = b.addExecutable(.{ .name = "mt", .root_module = e2e_mod, .use_llvm = true });

    const harness = b.addExecutable(.{ .name = "harness", .root_module = b.createModule(.{ .root_source_file = b.path("tests/arch/harness.zig"), .target = musl, .optimize = .ReleaseSafe }), .use_llvm = false });
    for ([_][2][]const u8{ .{ "e2e", "Run the end-to-end checks in an Arch container" }, .{ "e2e-debs", "Install real .deb and .rpm files in an Arch container" }, .{ "e2e-repos", "Add signed apt and dnf repos, tampered ones too, and install dependency chains in an Arch container" }, .{ "try", "Open an Arch container to try malta by hand" } }) |s| {
        const r = b.addRunArtifact(harness);
        r.addArg(s[0]);
        r.addArtifactArg(e2e_malta);
        r.addDirectoryArg(b.path("tests/arch"));
        r.addPassthruArgs();
        r.has_side_effects = true;
        b.step(s[0], s[1]).dependOn(&r.step);
    }

    const fp_mod = b.createModule(.{ .root_source_file = b.path("tests/flatpak/harness.zig"), .target = musl, .optimize = .ReleaseSafe });
    fp_mod.addAnonymousImport("gvariant", .{ .root_source_file = b.path("src/core/gvariant.zig") });
    const fp = b.addRunArtifact(b.addExecutable(.{ .name = "fpharness", .root_module = fp_mod, .use_llvm = false }));
    fp.addArtifactArg(e2e_malta);
    fp.addPassthruArgs();
    fp.has_side_effects = true;
    b.step("e2e-flatpak", "Install a local Flatpak repo with flatpak in a container and snapshot what it writes").dependOn(&fp.step);

    const bench_mod = b.createModule(.{ .root_source_file = b.path("src/main.zig"), .target = musl, .optimize = .ReleaseFast, .strip = true, .link_libc = true });
    bench_mod.addOptions("build_options", opts);
    bench_mod.addImport("vaxis", b.dependency("vaxis", .{ .target = musl, .optimize = .ReleaseFast }).module("vaxis"));
    const bench_malta = b.addExecutable(.{ .name = "mt", .root_module = bench_mod, .use_llvm = true });
    const bench = b.addRunArtifact(b.addExecutable(.{ .name = "bench", .root_module = b.createModule(.{ .root_source_file = b.path("src/bench.zig"), .target = musl, .optimize = .ReleaseFast }), .use_llvm = false }));
    bench.addArtifactArg(bench_malta);
    bench.addPassthruArgs();
    bench.setCwd(b.path("."));
    bench.has_side_effects = true;
    b.step("bench", "Benchmark malta against pacman in an archlinux container").dependOn(&bench.step);
}
