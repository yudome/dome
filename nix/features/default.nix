{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome.features;
  fetch = url: sha256: pkgs.fetchurl { inherit url sha256; };
  switch =
    description:
    lib.mkOption {
      type = lib.types.bool;
      default = false;
      inherit description;
    };
  nvidia = config.dome.hardware.nvidia.enable;
  cuda = with pkgs.cudaPackages; [
    cuda_cudart
    cuda_nvrtc
    libcublas
    libcurand
    libcufft
    cudnn
  ];
  bindings = fetch
    "https://files.pythonhosted.org/packages/a0/92/2350316ca99dde116d9e596161ad06df46899e982db027a5da379b22cb34/transcribe_cpp-0.6.0-py3-none-any.whl"
    "332a5bd73a62b6d63d6b2f06e4b52d9b3c2322de3674ba34609e75947cfae6b1";
  native = fetch
    "https://files.pythonhosted.org/packages/dd/91/ef1aaf3a0c59aab00cee9c0c7fc86491684b0d2a8f290a9a9fb9b34eed43/transcribe_cpp_native-0.6.0-py3-none-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl"
    "3e3bad2ba39de3ba6ebd3e9bee2a7a8bc50cf90e016394ba5be4d9703af90fbb";
  onnx = fetch
    "https://files.pythonhosted.org/packages/ce/8b/c48e90baf9b9389c4c709dae202938e03a01c7ffc792888bafcf60e9a6b6/onnxruntime_gpu-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl"
    "09637f3e38a1addc308dec5ef825a36eeb786e9615f45ec76aa29909df5cdd36";
  parakeet = fetch
    "https://huggingface.co/handy-computer/parakeet-ultra-gguf/resolve/a1539be1b849ea7463b88343e5277b373d0c4ea9/parakeet-ultra-Q8_0.gguf"
    "007a59761e9258779f189df396b50d12b83bb5b79e66df4b955c230d2f2a0a59";
  silero = fetch
    "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf"
    "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6";
  speech = pkgs.stdenv.mkDerivation {
    name = "dome-speech-env";
    dontUnpack = true;
    nativeBuildInputs = [
      pkgs.unzip
      pkgs.makeWrapper
      pkgs.autoPatchelfHook
    ];
    buildInputs = [
      pkgs.stdenv.cc.cc.lib
      pkgs.vulkan-loader
    ] ++ lib.optionals nvidia cuda;
    appendRunpaths = lib.optionals nvidia (
      [ "/run/opengl-driver/lib" ] ++ map (pkg: "${lib.getLib pkg}/lib") cuda
    );
    installPhase = ''
      mkdir -p "$out/bin" "$out/lib"
      unzip -q ${bindings} -d "$out/lib"
      unzip -q ${native} -d "$out/lib"
      makeWrapper ${pkgs.python3}/bin/python3 "$out/bin/python" --set NIX_PYTHONPATH "$out/lib"
      ln -s ${parakeet} "$out/parakeet-ultra-Q8_0.gguf"
      ln -s ${silero} "$out/silero-vad-v6.2-F32.gguf"
      ${lib.optionalString nvidia ''
        unzip -jq ${onnx} 'onnxruntime/capi/libonnxruntime.so.*' \
          'onnxruntime/capi/libonnxruntime_providers_cuda.so' \
          'onnxruntime/capi/libonnxruntime_providers_shared.so' -d "$out/lib"
        ln -s libonnxruntime.so.1.32.0 "$out/lib/libonnxruntime.so"
      ''}
    '';
    doInstallCheck = true;
    installCheckPhase = ''
      "$out/bin/python" -I -c 'import transcribe_cpp'
    '';
  };
  harnesses = {
    claude = {
      title = "Claude Code";
      package = pkgs.claude-code;
      unfree = [ "claude-code" ];
    };
    codex = {
      title = "Codex";
      package = pkgs.codex;
    };
    opencode = {
      title = "OpenCode";
      package = pkgs.opencode;
    };
    pi = {
      title = "Pi";
      package = pkgs.pi-coding-agent;
    };
  };
  enabledHarnesses = lib.filterAttrs (name: _: cfg.harnesses.${name}.enable) harnesses;
  features = {
    flatpak = { title = "Flatpak"; description = "Apps from Flathub, next to the ones from nixpkgs."; requires = [ "desktop" ]; };
    advancedTooling = { title = "Advanced tools"; description = "Extra terminal tools: lazygit, btop, strace, a second terminal."; };
    containers = { title = "Containers"; description = "Rootless Podman, also answering to the docker command."; };
    compatibility = { title = "Foreign programs"; description = "Run programs built for other distributions, and AppImages."; };
    speech = { title = "Speech recognition"; description = "Lupa speech with Vulkan and, on NVIDIA, CUDA text recognition."; };
    localAI = { title = "Local models"; description = "Ollama for local models, on this machine only."; };
    remoteAccess = { title = "Remote access"; description = "Reach this machine over Tailscale and SSH keys."; };
  };
in
{
  imports = [ ./gaming.nix ];

  options.dome.features = lib.mapAttrs (_: feature: {
    enable = switch feature.description;
  }) features // {
    harnesses = lib.mapAttrs (_: tool: {
      enable = switch "${tool.title}, a coding agent for the terminal.";
    }) harnesses;
  };

  config = lib.mkMerge [
    {
      dome.catalog =
        lib.mapAttrs' (name: feature: lib.nameValuePair "features.${name}" {
          inherit (feature) title;
          requires = feature.requires or [ ];
        }) features
        // lib.mapAttrs' (name: tool: lib.nameValuePair "features.harnesses.${name}" { inherit (tool) title; }) harnesses;

      environment.systemPackages = lib.mapAttrsToList (_: tool: tool.package) enabledHarnesses;
      dome.unfree = lib.concatMap (tool: tool.unfree or [ ]) (lib.attrValues enabledHarnesses);
    }
    (lib.mkIf cfg.flatpak.enable { services.flatpak.enable = true; })
    (lib.mkIf cfg.advancedTooling.enable {
      environment.systemPackages = [
        pkgs.alacritty
        pkgs.lazygit
        pkgs.btop
        pkgs.strace
        pkgs.nix-tree
      ];
    })
    (lib.mkIf cfg.containers.enable {
      virtualisation.podman = {
        enable = true;
        dockerCompat = true;
        defaultNetwork.settings.dns_enabled = true;
      };
    })
    (lib.mkIf cfg.compatibility.enable {
      programs.nix-ld.enable = true;
      programs.appimage = {
        enable = true;
        binfmt = true;
      };
    })
    (lib.mkIf cfg.speech.enable {
      dome.unfree = lib.optionals nvidia (
        map lib.getName cuda
        ++ [
          "cccl"
          "cuda_compat"
          "cuda_crt"
          "cuda_nvcc"
          "libnvjitlink"
          "libnvvm"
        ]
      );
      environment.etc."dome/speech".source = speech;
    })
    (lib.mkIf cfg.localAI.enable {
      services.ollama = {
        enable = true;
        host = "127.0.0.1";
      };
    })
    (lib.mkIf cfg.remoteAccess.enable {
      services.tailscale.enable = true;
      services.openssh = {
        enable = true;
        openFirewall = false;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "no";
        };
      };
      networking.firewall.interfaces.tailscale0.allowedTCPPorts = [ 22 ];
    })
  ];
}
