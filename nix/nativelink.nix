{ lib, actionPath, certificates, isLinux }:
let
  gb = 1000 * 1000 * 1000;
  filesystem = name: size: {
    inherit name;
    filesystem = {
      content_path = "@service@/${lib.toLower (lib.removeSuffix "_FILES" name)}";
      temp_path = "@service@/${lib.toLower (lib.removeSuffix "_FILES" name)}.tmp";
      eviction_policy.max_bytes = size;
    };
  };
  ref = name: { ref_store = { inherit name; }; };
  main = attrs: [ ({ instance_name = "main"; } // attrs) ];
  listener = port: {
    http = {
      socket_address = "127.0.0.1:${port}";
      tls = {
        cert_file = "@keys@/server.crt";
        key_file = "@keys@/server.key";
        client_ca_file = "@keys@/ca.crt";
      };
    };
  };
in
rec {
  settings = {
    cpus = "auto";
    memory_percent = "45";
    disk_gb = "40";
    idle_minutes = "10";
    slice_memory_high = "58%";
    slice_memory_max = "60%";
    slice_swap_max = "4G";
    slice_cpu_weight = "20";
    slice_io_weight = "20";
  };

  slice = {
    name = "dome-build.slice";
    sliceConfig = {
      MemoryHigh = settings.slice_memory_high;
      MemoryMax = settings.slice_memory_max;
      MemorySwapMax = settings.slice_swap_max;
      CPUWeight = settings.slice_cpu_weight;
      IOWeight = settings.slice_io_weight;
      TasksMax = "4096";
    };
  };

  serviceConfig = {
    OOMPolicy = "continue";
    LimitNOFILE = "65536";
  };

  config = {
    stores = [
      (filesystem "CAS" "@cas_bytes@")
      (filesystem "AC_FILES" (gb / 2))
      {
        name = "AC";
        completeness_checking = {
          backend = ref "AC_FILES";
          cas_store = ref "CAS";
        };
      }
      {
        name = "WORKER";
        fast_slow = {
          fast = ref "CAS";
          slow.noop = { };
        };
      }
    ];
    schedulers = [
      {
        name = "MAIN";
        simple = {
          supported_platform_properties = {
            cpu_count = "minimum";
            memory_kb = "minimum";
          };
          live_memory_veto = "memory_kb";
          reservation_hold.hold_after_s = 20;
          max_job_retries = 2;
          max_worker_loss_retries = 2;
        };
      }
    ];
    workers = [
      {
        local = {
          worker_api_endpoint = {
            uri = "grpcs://localhost:@worker_port@";
            tls_config = {
              ca_file = "@keys@/ca.crt";
              cert_file = "@keys@/client.crt";
              key_file = "@keys@/client.key";
            };
          };
          cas_fast_slow_store = "WORKER";
          upload_action_result.ac_store = "AC";
          work_directory = "@service@/work";
          platform_properties = {
            cpu_count.values = [ "@cpus@" ];
            memory_kb.values = [ "@memory_kb@" ];
          };
          experimental_active_input_leases = true;
          additional_environment = lib.mapAttrs (_: value: { inherit value; }) (
            {
              PATH = actionPath;
              SSL_CERT_FILE = certificates;
              GIT_SSL_CAINFO = certificates;
              NIX_SSL_CERT_FILE = certificates;
            }
            // lib.optionalAttrs isLinux { LD_LIBRARY_PATH = "@libraries@"; }
          );
        };
      }
    ];
    servers = [
      {
        name = "client";
        listener = listener "@port@";
        services = {
          cas = main { cas_store = "CAS"; };
          ac = main { ac_store = "AC"; };
          bytestream = main { cas_store = "CAS"; };
          execution = main {
            cas_store = "CAS";
            scheduler = "MAIN";
          };
          capabilities = main { remote_execution.scheduler = "MAIN"; };
        };
      }
      {
        name = "worker";
        listener = listener "@worker_port@";
        services.worker_api.scheduler = "MAIN";
      }
    ];
    global = {
      max_open_files = 24576;
      default_digest_hash_function = "blake3";
    };
  };
}
