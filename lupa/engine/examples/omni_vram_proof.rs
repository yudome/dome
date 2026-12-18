use std::ffi::CString;
use std::os::raw::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lupa_engine::{EngineClient, EngineEvent, Events, Placement, Residency};
use lupa_omni::{Config, estimate_vram};

struct Engine {
    child: Child,
    dir: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct DummyCuda {
    handle: *mut c_void,
    alloc: unsafe extern "C" fn(*mut *mut c_void, usize) -> c_int,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    allocations: Vec<*mut c_void>,
}

impl DummyCuda {
    fn new() -> Result<Self, String> {
        let paths = [
            "libcudart.so",
            "libcudart.so.13",
            "/opt/cuda/targets/x86_64-linux/lib/libcudart.so",
        ];
        let mut handle = std::ptr::null_mut();
        for path in paths {
            let path = CString::new(path).map_err(|error| error.to_string())?;
            handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !handle.is_null() {
                break;
            }
        }
        if handle.is_null() {
            return Err("could not dlopen libcudart".to_string());
        }
        let alloc_ptr = unsafe { libc::dlsym(handle, c"cudaMalloc".as_ptr()) };
        let free_ptr = unsafe { libc::dlsym(handle, c"cudaFree".as_ptr()) };
        if alloc_ptr.is_null() || free_ptr.is_null() {
            unsafe {
                libc::dlclose(handle);
            }
            return Err("libcudart missing cudaMalloc/cudaFree".to_string());
        }
        let alloc = unsafe {
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut *mut c_void, usize) -> c_int>(
                alloc_ptr,
            )
        };
        let free = unsafe {
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void) -> c_int>(free_ptr)
        };
        Ok(Self {
            handle,
            alloc,
            free,
            allocations: Vec::new(),
        })
    }

    fn alloc_mb(&mut self, mb: usize) -> Result<(), String> {
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let rc = unsafe { (self.alloc)(&mut ptr, mb * 1024 * 1024) };
        if rc != 0 {
            return Err(format!("cudaMalloc {mb} MiB failed rc={rc}"));
        }
        self.allocations.push(ptr);
        Ok(())
    }

    fn hold_free(&mut self, target_mb: u64) -> Result<(), String> {
        if self.allocations.is_empty() {
            self.alloc_mb(64)?;
        }
        for _ in 0..128 {
            let free = gpu_free_mb()?;
            if free <= target_mb.saturating_add(32) {
                return Ok(());
            }
            let delta = free.saturating_sub(target_mb).min(512) as usize;
            if let Err(error) = self.alloc_mb(delta) {
                let smaller = (delta / 4).max(32);
                if smaller >= delta {
                    return Err(error);
                }
                self.alloc_mb(smaller)?;
            }
        }
        Err(format!("could not reach {target_mb} MiB free"))
    }
}

impl Drop for DummyCuda {
    fn drop(&mut self) {
        for ptr in self.allocations.drain(..) {
            unsafe {
                (self.free)(ptr);
            }
        }
        unsafe {
            libc::dlclose(self.handle);
        }
    }
}

fn gpu_free_mb() -> Result<u64, String> {
    let output = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.free", "--format=csv,noheader,nounits"])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("nvidia-smi failed".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .filter_map(|line| line.trim().parse::<u64>().ok())
        .min()
        .ok_or_else(|| "nvidia-smi returned no free value".to_string())
}

fn marker_present() -> bool {
    let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
    Path::new(&home)
        .join("lupa-data/train/gemma/runs/TRAINING")
        .exists()
}

fn temp_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("lupa-omni-vram-proof-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn connect_retry(socket: &Path) -> Result<EngineClient, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match EngineClient::connect_to(socket) {
            Ok(client) => return Ok(client),
            Err(error) => {
                if Instant::now() >= deadline {
                    return Err(format!("connect failed: {error}"));
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn estimate_layers(layers: u32) -> Result<u64, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let output = Command::new(exe)
        .args(["--estimate-layers", &layers.to_string()])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "estimate child failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .find_map(|part| part.strip_prefix("needed_mb="))
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| format!("bad estimate output: {}", text.trim()))
}

fn placement_label(placement: Placement) -> String {
    match placement {
        Placement::Off => "off".to_string(),
        Placement::Cpu => "cpu".to_string(),
        Placement::Gpu => "gpu".to_string(),
        Placement::Partial(layers) => format!("partial:{layers}"),
    }
}

struct CaseResult {
    placement: Placement,
    used_mb: u64,
    worker_free_mb: Option<u64>,
    free_before_mb: u64,
    answer: String,
    latency_ms: f64,
}

fn run_case(
    client: &EngineClient,
    events: &Events,
    id: u64,
    question: &str,
) -> Result<CaseResult, String> {
    let free_before_mb = gpu_free_mb()?;
    let residency = client
        .warm_omni(true)
        .map_err(|error| format!("warm_omni: {error}"))?;
    if !residency.omni {
        return Err("omni did not load".to_string());
    }
    let status = client.status().map_err(|error| error.to_string())?;
    let placement = status.residency.placements.omni;
    let used_mb = status.vram.used_mb;
    let worker_free_mb = status.vram.device_free_mb;
    let start = Instant::now();
    client
        .omni_ask(id, question)
        .map_err(|error| format!("omni_ask: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let answer = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!("ask {id} timed out"));
        }
        match events.recv_timeout(remaining.min(Duration::from_millis(500))) {
            Some(EngineEvent::OmniAnswer { id: got, text }) if got == id => break text,
            Some(_) => {}
            None if Instant::now() >= deadline => return Err(format!("ask {id} timed out")),
            None => {}
        }
    };
    let latency_ms = start.elapsed().as_secs_f64() * 1000.0;
    let residency = client.unload().map_err(|error| error.to_string())?;
    if residency != Residency::default() {
        return Err(format!("unload left residency {residency:?}"));
    }
    thread::sleep(Duration::from_millis(300));
    Ok(CaseResult {
        placement,
        used_mb,
        worker_free_mb,
        free_before_mb,
        answer,
        latency_ms,
    })
}

fn print_case(label: &str, result: &CaseResult, estimate_needed_mb: Option<u64>) {
    let answer = result.answer.replace(['\n', '\r'], " ").trim().to_string();
    let estimate = estimate_needed_mb
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string());
    let worker_free = result
        .worker_free_mb
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string());
    println!(
        "({label}) omni=\"{}\" used_mb={} estimate_needed_mb={} free_before_mb={} worker_free_mb={} answer_ms={:.1} answer=\"{}\"",
        placement_label(result.placement),
        result.used_mb,
        estimate,
        result.free_before_mb,
        worker_free,
        result.latency_ms,
        answer
    );
}

fn spawn_engine(bin: &Path) -> Result<(Engine, EngineClient, Events), String> {
    let dir = temp_dir()?;
    let socket = dir.join("lupa-engine.sock");
    let child = Command::new(bin)
        .env("LUPA_ENGINE_SOCKET", &socket)
        .env("LUPA_ENGINE_IDLE_MS", "600000")
        .env_remove("LUPA_OMNI_GPU_LAYERS")
        .env_remove("LUPA_PLACEMENT_OMNI")
        .env_remove("LUPA_VRAM_BUDGET_MB")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("spawn engine: {error}"))?;
    let engine = Engine { child, dir };
    let client = connect_retry(&socket)?;
    let events = client.events();
    Ok((engine, client, events))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(position) = args.iter().position(|arg| arg == "--estimate-layers") {
        let layers = args
            .get(position + 1)
            .and_then(|value| value.parse::<i32>().ok())
            .expect("layers");
        let config = Config {
            n_gpu_layers: layers,
            ..Config::default()
        };
        match estimate_vram(&config) {
            Ok(estimate) => println!(
                "needed_mb={} required_mb={} free_mb={} devices={} layers={}",
                estimate.needed_mb(),
                estimate.required_mb(),
                estimate.free_mb(),
                estimate.devices,
                estimate.n_gpu_layers
            ),
            Err(error) => {
                eprintln!("estimate_vram: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(error) = run_proof(&args) {
        eprintln!("omni vram proof: {error}");
        std::process::exit(1);
    }
}

fn run_proof(args: &[String]) -> Result<(), String> {
    if marker_present() {
        return Err("Gemma TRAINING marker is present".to_string());
    }
    let initial_free = gpu_free_mb()?;
    if initial_free < 6144 {
        return Err(format!(
            "need >= 6144 MiB GPU free, have {initial_free} MiB"
        ));
    }
    let bin = args
        .windows(2)
        .find(|pair| pair[0] == "--bin")
        .map(|pair| PathBuf::from(&pair[1]))
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
            PathBuf::from(home).join(".local/bin/lupa-engine")
        });
    let (_engine, client, events) = spawn_engine(&bin)?;
    let question = "Reply with one word: ok";

    let full = run_case(&client, &events, 1, question)?;
    let full_estimate = estimate_layers(999)?;
    print_case("a", &full, Some(full_estimate));

    let mut dummy = DummyCuda::new()?;
    dummy.hold_free(2100)?;
    let partial = run_case(&client, &events, 2, question)?;
    let partial_estimate = match partial.placement {
        Placement::Partial(layers) => Some(estimate_layers(layers)?),
        _ => None,
    };
    print_case("b", &partial, partial_estimate);

    dummy.hold_free(1024)?;
    let cpu = run_case(&client, &events, 3, question)?;
    print_case("c", &cpu, None);

    let mut failures = Vec::new();
    if full.placement != Placement::Gpu {
        failures.push(format!(
            "(a) expected gpu, got {}",
            placement_label(full.placement)
        ));
    }
    if full.used_mb != full_estimate {
        failures.push(format!(
            "(a) used_mb {} != estimate {full_estimate}",
            full.used_mb
        ));
    }
    if full.answer.trim().is_empty() {
        failures.push("(a) empty answer".to_string());
    }
    if !matches!(partial.placement, Placement::Partial(layers) if layers > 0) {
        failures.push(format!(
            "(b) expected partial:<n>, got {}",
            placement_label(partial.placement)
        ));
    }
    if let Some(estimate) = partial_estimate
        && partial.used_mb != estimate
    {
        failures.push(format!(
            "(b) used_mb {} != estimate {estimate}",
            partial.used_mb
        ));
    }
    if partial.answer.trim().is_empty() {
        failures.push("(b) empty answer".to_string());
    }
    if cpu.placement != Placement::Cpu {
        failures.push(format!(
            "(c) expected cpu, got {}",
            placement_label(cpu.placement)
        ));
    }
    if cpu.used_mb != 0 {
        failures.push(format!("(c) used_mb {} != 0", cpu.used_mb));
    }
    if cpu.answer.trim().is_empty() {
        failures.push("(c) empty answer".to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}
