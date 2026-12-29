def _platform_impl(ctx):
    constraints = {}
    for dep in ctx.attrs.values:
        constraints.update(dep[ConfigurationInfo].constraints)
    cfg = ConfigurationInfo(constraints = constraints, values = {})
    return [DefaultInfo(), PlatformInfo(label = str(ctx.label.raw_target()), configuration = cfg)]

dome_platform = rule(
    impl = _platform_impl,
    attrs = {"values": attrs.list(attrs.dep(providers = [ConfigurationInfo]))},
)

def _executor(service, remote, image, salt, priority, cpu, memory_mb):
    if remote:
        properties = {
            "OSFamily": "linux",
            "Arch": "amd64",
            "container-image": "docker://" + image,
            "EstimatedCPU": str(cpu),
            "EstimatedMemory": str(memory_mb) + "M",
        }
        if salt:
            properties["salt"] = salt
        return CommandExecutorConfig(
            local_enabled = False,
            remote_enabled = True,
            remote_cache_enabled = True,
            use_limited_hybrid = False,
            allow_cache_uploads = True,
            max_cache_upload_mebibytes = 2048,
            remote_execution_properties = properties,
            priority = priority,
            remote_execution_use_case = "dome",
            remote_output_paths = "output_paths",
        )
    if not service:
        return CommandExecutorConfig(local_enabled = True, remote_enabled = False)
    return CommandExecutorConfig(
        local_enabled = True,
        remote_enabled = service == "on",
        remote_cache_enabled = True,
        use_limited_hybrid = service == "on",
        allow_cache_uploads = True,
        max_cache_upload_mebibytes = 2048,
        remote_execution_properties = {
            "cpu_count": str(cpu),
            "memory_kb": str(memory_mb * 1024),
        },
        priority = priority,
        remote_execution_use_case = "dome",
        remote_output_paths = "output_paths",
    )

def _exec_impl(ctx):
    constraints = {}
    for dep in ctx.attrs.values:
        constraints.update(dep[ConfigurationInfo].constraints)
    platforms = []
    for size, (cpu, memory_mb) in ctx.attrs.sizes.items():
        own = dict(constraints)
        own.update(ctx.attrs.size_values[size][ConfigurationInfo].constraints)
        platforms.append(ExecutionPlatformInfo(
            label = ctx.label.raw_target() if size == "small" else ctx.attrs.size_values[size].label.raw_target(),
            configuration = ConfigurationInfo(constraints = own, values = {}),
            executor_config = _executor(ctx.attrs.service, ctx.attrs.remote, ctx.attrs.image, ctx.attrs.salt, ctx.attrs.priority, cpu, memory_mb),
        ))
    return [
        DefaultInfo(),
        PlatformInfo(label = str(ctx.label.raw_target()), configuration = platforms[0].configuration),
        ExecutionPlatformRegistrationInfo(platforms = platforms),
    ]

dome_exec_platforms = rule(
    impl = _exec_impl,
    attrs = {
        "priority": attrs.int(),
        "service": attrs.string(),
        "remote": attrs.bool(),
        "image": attrs.string(),
        "salt": attrs.string(),
        "size_values": attrs.dict(attrs.string(), attrs.dep(providers = [ConfigurationInfo])),
        "sizes": attrs.dict(attrs.string(), attrs.tuple(attrs.int(), attrs.int())),
        "values": attrs.list(attrs.dep(providers = [ConfigurationInfo])),
    },
)
